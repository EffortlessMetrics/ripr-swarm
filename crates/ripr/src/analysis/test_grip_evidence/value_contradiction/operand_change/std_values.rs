//! #21662, #21671, #21675, #21680: more of the standard library over held
//! values: bit counts, orders, conversions that may fail, and parts of a text
//! or a list. A value that depends on the target, or a call that panics, is
//! not read.

use super::part_read::order;
use super::{Operand, exact_range, integer};
use ra_ap_syntax::{
    SyntaxNode,
    ast::{self, AstNode, HasName},
};
use std::cmp::Ordering;

/// `Ordering::Less`, whatever path spells it.
pub(super) fn ordering(path: &str) -> Option<&'static str> {
    let path = path
        .trim_start_matches("std::")
        .trim_start_matches("core::")
        .trim_start_matches("cmp::");
    ["Ordering::Less", "Ordering::Equal", "Ordering::Greater"]
        .into_iter()
        .find(|name| *name == path)
}

pub(super) fn ordered(value: Ordering) -> Operand {
    Operand::Path(String::from(match value {
        Ordering::Less => "Ordering::Less",
        Ordering::Equal => "Ordering::Equal",
        Ordering::Greater => "Ordering::Greater",
    }))
}

/// The order a held `Ordering::Less` stands for.
pub(super) fn as_ordering(value: &Operand) -> Option<Ordering> {
    let Operand::Path(path) = value else {
        return None;
    };
    match ordering(path)? {
        "Ordering::Less" => Some(Ordering::Less),
        "Ordering::Equal" => Some(Ordering::Equal),
        _ => Some(Ordering::Greater),
    }
}

fn some(value: Operand) -> Option<Operand> {
    Some(Operand::Maybe(Some(Box::new(value))))
}

fn text(value: &str) -> Operand {
    Operand::Text(value.to_owned())
}

/// An error of the standard library, which no expression can build.
fn failed(kind: impl Into<String>) -> Operand {
    Operand::Outcome(Err(Box::new(Operand::Path(kind.into()))))
}

/// `str::parse::<T>()` and `T::from_str_radix(text, radix)`.
pub(super) fn parsed(source: &str, to: &str, radix: Option<u32>) -> Option<Operand> {
    if radix.is_some_and(|radix| !(2..=36).contains(&radix)) {
        return None;
    }
    macro_rules! number {
        ($($ty:ident)*) => {
            match to {
                $(stringify!($ty) => {
                    let value = match radix {
                        Some(radix) => $ty::from_str_radix(source, radix),
                        None => source.parse::<$ty>(),
                    };
                    match value {
                        Ok(value) => integer(i128::from(value), Some(stringify!($ty))),
                        Err(error) => return Some(failed(format!("{:?}", error.kind()))),
                    }
                })*
                "usize" | "isize" => {
                    let wide = if to == "usize" { "u32" } else { "i32" };
                    // A number past 32 bits depends on the target.
                    return match parsed(source, wide, radix)? {
                        Operand::Outcome(Ok(value)) => match *value {
                            Operand::Int { value, .. } => Some(Operand::Outcome(Ok(Box::new(
                                integer(value, Some(if to == "usize" { "usize" } else { "isize" }))?,
                            )))),
                            _ => None,
                        },
                        Operand::Outcome(Err(error))
                            if matches!(error.as_ref(), Operand::Path(kind) if kind.ends_with("Overflow")) =>
                        {
                            None
                        }
                        error => Some(error),
                    };
                }
                "bool" if radix.is_none() => match source.parse() {
                    Ok(value) => Some(Operand::Bool(value)),
                    Err(_) => return Some(failed("ParseBoolError")),
                },
                "String" if radix.is_none() => Some(text(source)),
                "char" if radix.is_none() => {
                    if source.chars().count() != 1 {
                        return Some(failed("ParseCharError"));
                    }
                    Some(text(source))
                }
                "f64" | "f32" if radix.is_none() => {
                    let value: f64 = if to == "f32" {
                        source.parse::<f32>().map(f64::from).ok()
                    } else {
                        source.parse().ok()
                    }?;
                    super::float::Float::literal(value, Some(to)).map(Operand::Float)
                }
                _ => None,
            }
        };
    }
    let value = number!(u8 i8 u16 i16 u32 i32 u64 i64)?;
    Some(Operand::Outcome(Ok(Box::new(value))))
}

/// `u8::try_from(n)`.
pub(super) fn tried(value: i128, to: &'static str) -> Option<Operand> {
    if let Some(value) = integer(value, Some(to)) {
        return Some(Operand::Outcome(Ok(Box::new(value))));
    }
    // Past the width of the smallest target only the sign is certain.
    (exact_range(Some(to)).is_some() || (to == "usize" && value < 0))
        .then(|| failed("TryFromIntError"))
}

/// A method of the standard library that [`super::body_owner`] and
/// [`super::method_value`] do not read.
pub(super) fn method(name: &str, receiver: &Operand, arguments: &[Operand]) -> Option<Operand> {
    if matches!(name, "cmp" | "partial_cmp")
        && let [other] = arguments
    {
        if let (Operand::Float(left), Operand::Float(right)) = (receiver, other) {
            return (name == "partial_cmp")
                .then(|| Operand::Maybe(left.order(*right).map(|order| Box::new(ordered(order)))));
        }
        let order = ordered(order(receiver, other)?);
        return if name == "cmp" {
            Some(order)
        } else {
            some(order)
        };
    }
    if let Some(order) = as_ordering(receiver) {
        return match (name, arguments) {
            ("reverse", []) => Some(ordered(order.reverse())),
            ("then", [Operand::Path(_)]) => {
                Some(ordered(order.then(as_ordering(arguments.first()?)?)))
            }
            ("is_eq", []) => Some(Operand::Bool(order.is_eq())),
            ("is_ne", []) => Some(Operand::Bool(order.is_ne())),
            ("is_lt", []) => Some(Operand::Bool(order.is_lt())),
            ("is_le", []) => Some(Operand::Bool(order.is_le())),
            ("is_gt", []) => Some(Operand::Bool(order.is_gt())),
            ("is_ge", []) => Some(Operand::Bool(order.is_ge())),
            _ => None,
        };
    }
    match receiver {
        Operand::Int { value, ty } => of_integer(name, *value, (*ty)?, arguments),
        Operand::Text(held) => of_text(name, held, arguments),
        Operand::Vector(held) => of_list(name, held, true, arguments),
        Operand::List(held) => of_list(name, held, false, arguments),
        Operand::Bool(held) => match (name, arguments) {
            ("then_some", [value]) => Some(Operand::Maybe(held.then(|| Box::new(value.clone())))),
            _ => None,
        },
        Operand::Maybe(_) | Operand::Empty(_) | Operand::Outcome(_) => {
            of_payload(name, receiver, arguments)
        }
        _ => None,
    }
}

/// The unsigned type as wide as `ty`.
fn unsigned(ty: &str) -> Option<&'static str> {
    Some(match ty {
        "i8" | "u8" => "u8",
        "i16" | "u16" => "u16",
        "i32" | "u32" => "u32",
        "i64" | "u64" => "u64",
        "isize" | "usize" => "usize",
        _ => return None,
    })
}

fn of_integer(name: &str, value: i128, ty: &'static str, arguments: &[Operand]) -> Option<Operand> {
    let is_unsigned = ty.starts_with('u');
    let count = |value: u32| integer(i128::from(value), Some("u32"));
    let same = |value: i128| integer(value, Some(ty));
    // The bits of a type whose width every target agrees on.
    let bits = || {
        let (low, high) = exact_range(Some(ty))?;
        let width = (high - low + 1).trailing_zeros();
        let mask = (1u128 << width) - 1;
        Some((value.cast_unsigned() & mask, width, mask))
    };
    let from_bits = |held: u128| {
        let (low, high) = exact_range(Some(ty))?;
        same(super::wrap_to_width(i128::try_from(held).ok()?, low, high))
    };
    let other = || match arguments {
        [Operand::Int { value, .. }] => Some(*value),
        _ => None,
    };
    match (name, arguments.len()) {
        ("count_ones", 0) => count(bits()?.0.count_ones()),
        ("count_zeros", 0) => {
            let (held, width, _) = bits()?;
            count(width - held.count_ones())
        }
        ("leading_zeros", 0) => {
            let (held, width, _) = bits()?;
            count(held.leading_zeros() - (128 - width))
        }
        ("trailing_zeros", 0) => {
            let (held, width, _) = bits()?;
            count(held.trailing_zeros().min(width))
        }
        ("leading_ones", 0) => {
            let (held, width, mask) = bits()?;
            count((!held & mask).leading_zeros() - (128 - width))
        }
        ("trailing_ones", 0) => count(bits()?.0.trailing_ones()),
        ("rotate_left" | "rotate_right", 1) => {
            let (held, width, mask) = bits()?;
            let by = u32::try_from(other()?).ok()? % width;
            let left = if name == "rotate_left" {
                by
            } else {
                (width - by) % width
            };
            from_bits(((held << left) | (held >> (width - left))) & mask)
        }
        ("swap_bytes", 0) => {
            let (held, width, _) = bits()?;
            from_bits(held.swap_bytes() >> (128 - width))
        }
        ("unsigned_abs", 0) if !is_unsigned => integer(value.checked_abs()?, unsigned(ty)),
        ("isqrt", 0) if value >= 0 => same(value.isqrt()),
        ("ilog2", 0) if value > 0 => count(value.ilog2()),
        ("ilog10", 0) if value > 0 => count(value.ilog10()),
        ("next_power_of_two", 0) if is_unsigned => same(i128::from(
            u64::try_from(value).ok()?.checked_next_power_of_two()?,
        )),
        ("checked_neg", 0) => {
            exact_range(Some(ty))?;
            Some(Operand::Maybe(same(value.checked_neg()?).map(Box::new)))
        }
        ("wrapping_neg", 0) => {
            let (low, high) = exact_range(Some(ty))?;
            same(super::wrap_to_width(value.checked_neg()?, low, high))
        }
        ("is_multiple_of", 1) if is_unsigned => {
            let by = other()?;
            Some(Operand::Bool(if by == 0 {
                value == 0
            } else {
                value % by == 0
            }))
        }
        ("abs_diff", 1) => integer(value.checked_sub(other()?)?.checked_abs()?, unsigned(ty)),
        ("div_ceil", 1) if is_unsigned => {
            let by = other().filter(|by| *by > 0)?;
            same(value.checked_add(by - 1)? / by)
        }
        ("next_multiple_of", 1) if is_unsigned => {
            let by = other().filter(|by| *by > 0)?;
            same((value.checked_add(by - 1)? / by).checked_mul(by)?)
        }
        ("checked_rem", 1) => match other()? {
            0 => Some(Operand::Maybe(None)),
            -1 => None,
            by => some(same(value.checked_rem(by)?)?),
        },
        ("checked_pow" | "saturating_pow" | "wrapping_pow", 1) => {
            let (low, high) = exact_range(Some(ty))?;
            let exact = value.checked_pow(u32::try_from(other()?).ok()?)?;
            match name {
                "checked_pow" => Some(Operand::Maybe(same(exact).map(Box::new))),
                "saturating_pow" => same(exact.clamp(low, high)),
                _ => same(super::wrap_to_width(exact, low, high)),
            }
        }
        ("overflowing_add" | "overflowing_sub" | "overflowing_mul", 1) => {
            let (low, high) = exact_range(Some(ty))?;
            let exact = match name {
                "overflowing_add" => value.checked_add(other()?)?,
                "overflowing_sub" => value.checked_sub(other()?)?,
                _ => value.checked_mul(other()?)?,
            };
            let past = !(low..=high).contains(&exact);
            Some(Operand::List(vec![
                same(super::wrap_to_width(exact, low, high))?,
                Operand::Bool(past),
            ]))
        }
        _ => None,
    }
}

fn of_text(name: &str, held: &str, arguments: &[Operand]) -> Option<Operand> {
    // `text.split(['-', '_'])`: only characters may be listed there.
    if let [Operand::List(letters)] = arguments {
        let letters = letters
            .iter()
            .map(|one| match one {
                Operand::Text(one) => letter(one),
                _ => None,
            })
            .collect::<Option<Vec<char>>>()?;
        return super::closures::over_a_text(name, held, &|one| Some(letters.contains(&one)));
    }
    let texts = |parts: Vec<&str>| Operand::Vector(parts.into_iter().map(text).collect());
    let pair = |parts: Option<(&str, &str)>| {
        Operand::Maybe(
            parts.map(|(left, right)| Box::new(Operand::List(vec![text(left), text(right)]))),
        )
    };
    if let [Operand::Text(part)] = arguments {
        let part = part.as_str();
        return match name {
            "strip_prefix" => Some(Operand::Maybe(
                held.strip_prefix(part).map(|rest| Box::new(text(rest))),
            )),
            "strip_suffix" => Some(Operand::Maybe(
                held.strip_suffix(part).map(|rest| Box::new(text(rest))),
            )),
            "split_once" => Some(pair(held.split_once(part))),
            "rsplit_once" => Some(pair(held.rsplit_once(part))),
            "rsplit" => Some(texts(held.rsplit(part).collect())),
            "split_terminator" => Some(texts(held.split_terminator(part).collect())),
            "split_inclusive" => Some(texts(held.split_inclusive(part).collect())),
            "matches" => Some(texts(held.matches(part).collect())),
            // `""` never stops these.
            _ if part.is_empty() => None,
            "trim_start_matches" => Some(text(held.trim_start_matches(part))),
            "trim_end_matches" => Some(text(held.trim_end_matches(part))),
            // Only a character is taken from both ends.
            "trim_matches" => {
                let mut letters = part.chars();
                let letter = letters.next().filter(|_| letters.next().is_none())?;
                Some(text(held.trim_matches(letter)))
            }
            _ => None,
        };
    }
    match (name, arguments) {
        ("replace", [Operand::Text(from), Operand::Text(to)]) => {
            Some(text(&held.replace(from.as_str(), to)))
        }
        (
            "replacen",
            [
                Operand::Text(from),
                Operand::Text(to),
                Operand::Int { value, .. },
            ],
        ) => Some(text(&held.replacen(
            from.as_str(),
            to,
            usize::try_from(*value).ok()?,
        ))),
        ("splitn" | "rsplitn", [Operand::Int { value, .. }, Operand::Text(part)]) => {
            let most = usize::try_from(*value).ok()?;
            Some(texts(if name == "splitn" {
                held.splitn(most, part.as_str()).collect()
            } else {
                held.rsplitn(most, part.as_str()).collect()
            }))
        }
        ("repeat", [Operand::Int { value, .. }]) => {
            let times = usize::try_from(*value).ok().filter(|times| *times <= 256)?;
            Some(text(&held.repeat(times)))
        }
        ("split_whitespace" | "split_ascii_whitespace", []) if held.is_ascii() => {
            Some(texts(held.split_ascii_whitespace().collect()))
        }
        ("char_indices", []) => held
            .char_indices()
            .map(|(at, letter)| {
                let at = integer(i128::try_from(at).ok()?, Some("usize"))?;
                Some(Operand::List(vec![at, Operand::Text(letter.into())]))
            })
            .collect::<Option<_>>()
            .map(Operand::Vector),
        ("into_boxed_str" | "into_string" | "into_owned", []) => Some(text(held)),
        ("is_ascii", []) => Some(Operand::Bool(held.is_ascii())),
        ("to_digit", [Operand::Int { value, .. }]) => {
            let radix = u32::try_from(*value)
                .ok()
                .filter(|radix| (2..=36).contains(radix))?;
            Some(Operand::Maybe(match letter(held)?.to_digit(radix) {
                Some(digit) => Some(Box::new(integer(i128::from(digit), Some("u32"))?)),
                None => None,
            }))
        }
        ("is_ascii_digit", []) => Some(Operand::Bool(letter(held)?.is_ascii_digit())),
        ("is_ascii_alphabetic", []) => Some(Operand::Bool(letter(held)?.is_ascii_alphabetic())),
        ("is_ascii_alphanumeric", []) => Some(Operand::Bool(letter(held)?.is_ascii_alphanumeric())),
        ("is_ascii_punctuation", []) => Some(Operand::Bool(letter(held)?.is_ascii_punctuation())),
        // Other letters follow the Unicode tables of the toolchain.
        _ if !held.is_ascii() || !arguments.is_empty() => None,
        ("is_numeric", []) => Some(Operand::Bool(letter(held)?.is_ascii_digit())),
        ("is_alphabetic", []) => Some(Operand::Bool(letter(held)?.is_ascii_alphabetic())),
        ("is_alphanumeric", []) => Some(Operand::Bool(letter(held)?.is_ascii_alphanumeric())),
        ("is_uppercase" | "is_ascii_uppercase", []) => {
            Some(Operand::Bool(letter(held)?.is_ascii_uppercase()))
        }
        ("is_lowercase" | "is_ascii_lowercase", []) => {
            Some(Operand::Bool(letter(held)?.is_ascii_lowercase()))
        }
        ("is_whitespace", []) => Some(Operand::Bool(letter(held)?.is_whitespace())),
        _ => None,
    }
}

/// The one letter of a text that is held for a `char`.
fn letter(held: &str) -> Option<char> {
    let mut letters = held.chars();
    letters.next().filter(|_| letters.next().is_none())
}

/// `values` as one text, when each is a text.
pub(super) fn joined(values: &[Operand], between: &str) -> Option<Operand> {
    let parts = values
        .iter()
        .map(|value| match value {
            Operand::Text(part) => Some(part.as_str()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Operand::Text(parts.join(between)))
}

/// What `collect()` gives for a target of `Result<Vec<_>, _>` or
/// `Option<Vec<_>>`: the first failure, or every payload.
pub(super) fn all_or_first(values: &[Operand]) -> Option<Operand> {
    let mut held = Vec::new();
    let is_outcome = matches!(values.first()?, Operand::Outcome(_));
    for value in values {
        match value {
            Operand::Outcome(Ok(value)) if is_outcome => held.push(value.as_ref().clone()),
            Operand::Outcome(Err(_)) if is_outcome => return Some(value.clone()),
            Operand::Maybe(Some(value)) if !is_outcome => held.push(value.as_ref().clone()),
            Operand::Maybe(None) | Operand::Empty(_) if !is_outcome => {
                return Some(Operand::Maybe(None));
            }
            _ => return None,
        }
    }
    let held = Box::new(Operand::Vector(held));
    Some(if is_outcome {
        Operand::Outcome(Ok(held))
    } else {
        Operand::Maybe(Some(held))
    })
}

/// `is_vector` tells a list or an iterator from an array or a tuple.
fn of_list(
    name: &str,
    held: &[Operand],
    is_vector: bool,
    arguments: &[Operand],
) -> Option<Operand> {
    let vectors = |parts: Vec<&[Operand]>| Operand::Vector(parts.into_iter().map(vector).collect());
    let size = || match arguments {
        [Operand::Int { value, .. }] => usize::try_from(*value).ok(),
        _ => None,
    };
    match (name, arguments) {
        ("join", [Operand::Text(between)]) => return joined(held, between),
        ("binary_search", [wanted]) => {
            let orders = held
                .iter()
                .map(|value| order(value, wanted))
                .collect::<Option<Vec<_>>>()?;
            // Std leaves open what a list out of order gives, and which one of
            // several equal values it finds.
            if !orders.is_sorted() || orders.iter().filter(|order| order.is_eq()).count() > 1 {
                return None;
            }
            let before = orders.iter().take_while(|order| order.is_lt()).count();
            let at = Box::new(integer(i128::try_from(before).ok()?, Some("usize"))?);
            return Some(Operand::Outcome(if orders.contains(&Ordering::Equal) {
                Ok(at)
            } else {
                Err(at)
            }));
        }
        ("concat", []) => {
            if held.is_empty() {
                return None;
            }
            return joined(held, "").or_else(|| flat(held));
        }
        ("windows", _) => {
            return Some(vectors(
                held.windows(size().filter(|size| *size > 0)?).collect(),
            ));
        }
        ("chunks", _) => {
            return Some(vectors(
                held.chunks(size().filter(|size| *size > 0)?).collect(),
            ));
        }
        ("chunks_exact", _) => {
            let size = size().filter(|size| *size > 0)?;
            return Some(vectors(held.chunks_exact(size).collect()));
        }
        ("split_at", _) => {
            let (left, right) = held.split_at_checked(size()?)?;
            return Some(Operand::List(vec![vector(left), vector(right)]));
        }
        ("split_first" | "split_last", []) => {
            let parts = if name == "split_first" {
                held.split_first()
            } else {
                held.split_last()
            };
            return Some(Operand::Maybe(parts.map(|(one, rest)| {
                Box::new(Operand::List(vec![one.clone(), vector(rest)]))
            })));
        }
        ("starts_with" | "ends_with", [Operand::Vector(part) | Operand::List(part)]) => {
            let at = if name == "starts_with" {
                held.get(..part.len())
            } else {
                held.len()
                    .checked_sub(part.len())
                    .and_then(|from| held.get(from..))
            };
            return Some(Operand::Bool(at.is_some_and(|at| {
                at.iter().zip(part).all(|(left, right)| left.same(right))
            })));
        }
        _ => {}
    }
    if !is_vector {
        return None;
    }
    match (name, arguments) {
        ("flatten", []) => flat(held),
        ("enumerate", []) => held
            .iter()
            .enumerate()
            .map(|(at, value)| {
                let at = integer(i128::try_from(at).ok()?, Some("usize"))?;
                Some(Operand::List(vec![at, value.clone()]))
            })
            .collect::<Option<_>>()
            .map(Operand::Vector),
        ("zip", [Operand::Vector(other) | Operand::List(other)]) => Some(Operand::Vector(
            held.iter()
                .zip(other)
                .map(|(left, right)| Operand::List(vec![left.clone(), right.clone()]))
                .collect(),
        )),
        ("chain", [Operand::Vector(other) | Operand::List(other)]) => {
            Some(Operand::Vector([held, other].concat()))
        }
        ("step_by", _) => {
            let step = size().filter(|step| *step > 0)?;
            Some(Operand::Vector(
                held.iter().step_by(step).cloned().collect(),
            ))
        }
        _ => None,
    }
}

fn vector(values: &[Operand]) -> Operand {
    Operand::Vector(values.to_vec())
}

/// The payloads and elements of the values, one after the other.
fn flat(values: &[Operand]) -> Option<Operand> {
    let mut all = Vec::new();
    for value in values {
        match value {
            Operand::Maybe(None) | Operand::Empty(_) | Operand::Outcome(Err(_)) => {}
            Operand::Maybe(Some(value)) | Operand::Outcome(Ok(value)) => {
                all.push(value.as_ref().clone());
            }
            Operand::Vector(values) | Operand::List(values) => all.extend(values.iter().cloned()),
            _ => return None,
        }
    }
    Some(Operand::Vector(all))
}

fn of_payload(name: &str, receiver: &Operand, arguments: &[Operand]) -> Option<Operand> {
    let held = match receiver {
        Operand::Maybe(held) => Some(held.as_deref()),
        Operand::Empty(_) => Some(None),
        _ => None,
    };
    match (name, held, arguments) {
        ("as_deref" | "as_ref", _, []) => Some(receiver.clone()),
        ("flatten", Some(None), []) => Some(Operand::Maybe(None)),
        ("flatten", Some(Some(inner @ (Operand::Maybe(_) | Operand::Empty(_)))), []) => {
            Some(inner.clone())
        }
        ("ok_or", Some(held), [error]) => Some(Operand::Outcome(match held {
            Some(value) => Ok(Box::new(value.clone())),
            None => Err(Box::new(error.clone())),
        })),
        ("and", Some(held), [other]) => Some(if held.is_some() {
            other.clone()
        } else {
            Operand::Maybe(None)
        }),
        ("xor", Some(held), [other @ (Operand::Maybe(_) | Operand::Empty(_))]) => {
            Some(match (held, other) {
                (Some(_), Operand::Empty(_) | Operand::Maybe(None)) => receiver.clone(),
                (None, Operand::Maybe(Some(_))) => other.clone(),
                _ => Operand::Maybe(None),
            })
        }
        ("zip", Some(held), [other @ (Operand::Maybe(_) | Operand::Empty(_))]) => {
            let pair = match (held, other) {
                (Some(left), Operand::Maybe(Some(right))) => Some(Box::new(Operand::List(vec![
                    left.clone(),
                    right.as_ref().clone(),
                ]))),
                _ => None,
            };
            Some(Operand::Maybe(pair))
        }
        ("err", None, []) => match receiver {
            Operand::Outcome(held) => Some(Operand::Maybe(held.as_ref().err().cloned())),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests;

/// Whether std declares this method for `&self`, `str` or a slice. A trait the
/// file implements for `String` or `Vec` may be asked before it: `held.repeat(3)`
/// is the trait's own `repeat(self, ..)`.
pub(super) fn found_through_a_reference(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "append",
        "as_deref",
        "as_ref",
        "bytes",
        "char_indices",
        "chars",
        "chunks",
        "chunks_exact",
        "clear",
        "concat",
        "contains",
        "dedup",
        "ends_with",
        "eq_ignore_ascii_case",
        "extend",
        "find",
        "first",
        "get",
        "insert",
        "is_ascii",
        "is_empty",
        "is_err",
        "is_none",
        "is_ok",
        "is_some",
        "iter",
        "join",
        "last",
        "len",
        "lines",
        "pop",
        "push",
        "push_str",
        "remove",
        "repeat",
        "replace",
        "replacen",
        "retain",
        "reverse",
        "rfind",
        "rsplit",
        "rsplit_once",
        "rsplitn",
        "sort",
        "sort_by",
        "sort_by_key",
        "sort_unstable",
        "split",
        "split_at",
        "split_first",
        "split_inclusive",
        "split_last",
        "split_once",
        "split_whitespace",
        "splitn",
        "starts_with",
        "strip_prefix",
        "strip_suffix",
        "swap",
        "to_ascii_lowercase",
        "to_ascii_uppercase",
        "to_lowercase",
        "to_uppercase",
        "to_vec",
        "trim",
        "trim_end",
        "trim_end_matches",
        "trim_matches",
        "trim_start",
        "trim_start_matches",
        "truncate",
        "windows",
    ];
    NAMES.contains(&name)
}

/// Whether `method` is a trait's own that the file gives to a type it does not
/// declare, or to none at all.
pub(super) fn of_a_type_of_std(method: &SyntaxNode) -> bool {
    let Some(file) = method.ancestors().last() else {
        return true;
    };
    let last = |ty: Option<ast::Type>| match ty? {
        ast::Type::PathType(path) => Some(path.path()?.segment()?.name_ref()?.text().to_string()),
        _ => None,
    };
    let of_another = |given: &ast::Impl| {
        last(given.self_ty()).is_none_or(|ty| {
            !file
                .descendants()
                .filter_map(ast::Adt::cast)
                .any(|item| item.name().is_some_and(|name| name.text() == ty))
        })
    };
    if let Some(given) = method.ancestors().find_map(ast::Impl::cast) {
        return given.trait_().is_some() && of_another(&given);
    }
    let Some(declared) = method.ancestors().find_map(ast::Trait::cast) else {
        return false;
    };
    let mut given = file
        .descendants()
        .filter_map(ast::Impl::cast)
        .filter(|given| {
            last(given.trait_())
                .zip(declared.name())
                .is_none_or(|(of, name)| of == name.text())
                && given.trait_().is_some()
        })
        .peekable();
    given.peek().is_none() || given.any(|given| of_another(&given))
}
