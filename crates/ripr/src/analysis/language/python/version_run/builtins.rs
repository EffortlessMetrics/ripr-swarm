//! The operators, functions and methods [`super`] reads.

use super::{MAX_SIZE, Number, Value, entry};
use rustpython_parser::ast;
use std::cmp::Ordering;

pub(super) fn arithmetic(op: &ast::Operator, left: Value, right: Value) -> Option<Value> {
    match (op, &left, &right) {
        (ast::Operator::Add, Value::Str(left), Value::Str(right)) => {
            return Some(Value::Str(format!("{left}{right}")));
        }
        (ast::Operator::Add, Value::List(left), Value::List(right)) => {
            return Some(Value::List([left.as_slice(), right].concat()));
        }
        (ast::Operator::Add, Value::Tuple(left), Value::Tuple(right)) => {
            return Some(Value::Tuple([left.as_slice(), right].concat()));
        }
        (ast::Operator::Mult, Value::Str(text), Value::Int(count))
        | (ast::Operator::Mult, Value::Int(count), Value::Str(text)) => {
            let count = usize::try_from((*count).max(0)).ok()?;
            return (text.len().checked_mul(count)? <= MAX_SIZE)
                .then(|| Value::Str(text.repeat(count)));
        }
        _ => {}
    }
    match (left.number()?, right.number()?) {
        (Number::Int(left), Number::Int(right)) => {
            let value = match op {
                ast::Operator::Add => left.checked_add(right)?,
                ast::Operator::Sub => left.checked_sub(right)?,
                ast::Operator::Mult => left.checked_mul(right)?,
                ast::Operator::FloorDiv => floor(left, right)?.0,
                ast::Operator::Mod => floor(left, right)?.1,
                ast::Operator::Pow => left.checked_pow(u32::try_from(right).ok()?)?,
                ast::Operator::Div => {
                    let (left, right) = (Number::Int(left).float()?, Number::Int(right).float()?);
                    return float(left / right);
                }
                _ => return None,
            };
            Some(Value::Int(value))
        }
        (left, right) => {
            let (left, right) = (left.float()?, right.float()?);
            float(match op {
                ast::Operator::Add => left + right,
                ast::Operator::Sub => left - right,
                ast::Operator::Mult => left * right,
                ast::Operator::Div => left / right,
                _ => return None,
            })
        }
    }
}

/// A finite result: Python raises where Rust gives an infinity for `/ 0`.
fn float(value: f64) -> Option<Value> {
    value.is_finite().then_some(Value::Float(value))
}

/// Python's `//` and `%`: the remainder takes the divisor's sign.
fn floor(left: i128, right: i128) -> Option<(i128, i128)> {
    let quotient = left.checked_div(right)?;
    let remainder = left.checked_rem(right)?;
    if remainder != 0 && (remainder < 0) != (right < 0) {
        Some((quotient.checked_sub(1)?, remainder.checked_add(right)?))
    } else {
        Some((quotient, remainder))
    }
}

pub(super) fn compare(op: &ast::CmpOp, left: &Value, right: &Value) -> Option<bool> {
    let ordered = |by: fn(Ordering) -> bool| order(left, right).map(by);
    match op {
        ast::CmpOp::Eq => left.equals(right),
        ast::CmpOp::NotEq => left.equals(right).map(|same| !same),
        ast::CmpOp::Lt => ordered(Ordering::is_lt),
        ast::CmpOp::LtE => ordered(Ordering::is_le),
        ast::CmpOp::Gt => ordered(Ordering::is_gt),
        ast::CmpOp::GtE => ordered(Ordering::is_ge),
        ast::CmpOp::Is => identical(left, right),
        ast::CmpOp::IsNot => identical(left, right).map(|same| !same),
        ast::CmpOp::In => holds(right, left),
        ast::CmpOp::NotIn => holds(right, left).map(|held| !held),
    }
}

/// `is` for the values that exist once.
fn identical(left: &Value, right: &Value) -> Option<bool> {
    match (left, right) {
        (Value::None, Value::None) => Some(true),
        (Value::Bool(left), Value::Bool(right)) => Some(left == right),
        (Value::None | Value::Bool(_), _) | (_, Value::None | Value::Bool(_)) => Some(false),
        _ => None,
    }
}

fn order(left: &Value, right: &Value) -> Option<Ordering> {
    match (left, right) {
        (Value::Str(left), Value::Str(right)) => Some(left.cmp(right)),
        (left, right) => left.number()?.compare(right.number()?),
    }
}

fn holds(of: &Value, value: &Value) -> Option<bool> {
    match (of, value) {
        (Value::Str(text), Value::Str(part)) => Some(text.contains(part.as_str())),
        (Value::List(items) | Value::Tuple(items), value) => {
            let mut held = false;
            for item in items {
                held |= item.equals(value)?;
            }
            Some(held)
        }
        (Value::Dict(entries), value) => entry(entries, value).map(|found| found.is_some()),
        _ => None,
    }
}

/// `of[index]`. A missing one raises.
pub(super) fn item(of: &Value, index: &Value) -> Option<Value> {
    if let Value::Dict(entries) = of {
        return entry(entries, index)?.cloned();
    }
    let Value::Int(index) = index else {
        return None;
    };
    let at = |length: usize| {
        let length = i128::try_from(length).ok()?;
        let index = if *index < 0 {
            index.checked_add(length)?
        } else {
            *index
        };
        usize::try_from(index).ok()
    };
    match of {
        Value::Str(text) => {
            let at = at(text.len())?;
            text.get(at..at.checked_add(1)?)
                .map(|letter| Value::Str(letter.to_string()))
        }
        Value::List(items) | Value::Tuple(items) => items.get(at(items.len())?).cloned(),
        _ => None,
    }
}

/// `of[lower:upper:step]` for a step of one, and `of[::-1]`.
pub(super) fn slice(
    of: Value,
    lower: Option<i128>,
    upper: Option<i128>,
    step: Option<i128>,
) -> Option<Value> {
    let reversed = match step {
        None | Some(1) => false,
        Some(-1) if lower.is_none() && upper.is_none() => true,
        Some(_) => return None,
    };
    let range = |length: usize| {
        let length = i128::try_from(length).ok()?;
        let clamp = |bound: Option<i128>, default: i128| match bound {
            None => Some(default),
            Some(at) if at < 0 => Some(at.checked_add(length)?.max(0)),
            Some(at) => Some(at.min(length)),
        };
        let start = usize::try_from(clamp(lower, 0)?).ok()?;
        let stop = usize::try_from(clamp(upper, length)?).ok()?;
        Some(start..stop.max(start))
    };
    let items = |items: Vec<Value>| {
        let mut kept = items.get(range(items.len())?)?.to_vec();
        if reversed {
            kept.reverse();
        }
        Some(kept)
    };
    match of {
        Value::Str(text) => {
            let kept = text.get(range(text.len())?)?;
            Some(Value::Str(if reversed {
                kept.chars().rev().collect()
            } else {
                kept.to_string()
            }))
        }
        Value::List(of) => items(of).map(Value::List),
        Value::Tuple(of) => items(of).map(Value::Tuple),
        _ => None,
    }
}

fn length(of: usize) -> Option<Value> {
    i128::try_from(of).ok().map(Value::Int)
}

/// A call of a built-in function.
pub(super) fn function(name: &str, arguments: &[Value]) -> Option<Value> {
    match (name, arguments) {
        ("len", [Value::Str(text)]) => length(text.len()),
        ("len", [Value::List(items) | Value::Tuple(items)]) => length(items.len()),
        ("len", [Value::Dict(entries)]) => length(entries.len()),
        ("str", [value]) => value.display().map(Value::Str),
        ("bool", [value]) => Some(Value::Bool(value.truth())),
        ("abs", [value]) => match value.number()? {
            Number::Int(value) => value.checked_abs().map(Value::Int),
            Number::Float(value) => Some(Value::Float(value.abs())),
        },
        ("int", [Value::Str(text)]) => {
            let digits = text.trim_matches(SPACE);
            let bare = digits.strip_prefix(['-', '+']).unwrap_or(digits);
            (!bare.is_empty() && bare.bytes().all(|digit| digit.is_ascii_digit()))
                .then(|| digits.parse().ok().map(Value::Int))?
        }
        ("int", [value]) => match value.number()? {
            Number::Int(value) => Some(Value::Int(value)),
            Number::Float(value) => {
                (value.abs() < 1e15).then_some(Value::Int(value.trunc() as i128))
            }
        },
        ("float", [Value::Str(text)]) => {
            let digits = text.trim_matches(SPACE);
            // Rust also reads `.5`, `5.` and `inf`; Python agrees on the
            // first two, and neither spelling of the last is digits.
            (digits.bytes().any(|digit| digit.is_ascii_digit())
                && digits
                    .bytes()
                    .all(|digit| digit.is_ascii_digit() || matches!(digit, b'.' | b'-' | b'+')))
            .then(|| digits.parse().ok().and_then(float))?
        }
        ("float", [value]) => value.number()?.float().map(Value::Float),
        ("round", [value]) => match value.number()? {
            Number::Int(value) => Some(Value::Int(value)),
            Number::Float(value) => {
                // A tie goes to the even neighbor; leave it unread.
                (value.abs() < 1e15 && (value.fract().abs() - 0.5).abs() > f64::EPSILON)
                    .then_some(Value::Int(value.round() as i128))
            }
        },
        ("min" | "max", [Value::List(items) | Value::Tuple(items)]) => best(name, items),
        ("min" | "max", [_, _, ..]) => best(name, arguments),
        ("sum", [Value::List(items) | Value::Tuple(items)]) => {
            function("sum", &[Value::Tuple(items.clone()), Value::Int(0)])
        }
        ("sum", [Value::List(items) | Value::Tuple(items), Value::Int(start)]) => {
            let mut total = Value::Int(*start);
            for item in items {
                // Python 3.12 adds floats with a correction term.
                let Value::Int(_) = item else {
                    return None;
                };
                total = arithmetic(&ast::Operator::Add, total, item.clone())?;
            }
            Some(total)
        }
        ("all", [Value::List(items) | Value::Tuple(items)]) => {
            Some(Value::Bool(items.iter().all(Value::truth)))
        }
        ("any", [Value::List(items) | Value::Tuple(items)]) => {
            Some(Value::Bool(items.iter().any(Value::truth)))
        }
        ("sorted", [Value::List(items) | Value::Tuple(items)]) => {
            let mut sorted: Vec<Value> = Vec::new();
            for item in items {
                let mut at = 0;
                for held in &sorted {
                    at += usize::from(!order(held, item)?.is_gt());
                }
                sorted.insert(at, item.clone());
            }
            Some(Value::List(sorted))
        }
        ("list" | "sorted", [Value::Dict(entries)]) => function(name, &[keys(entries)]),
        ("list", [Value::List(items) | Value::Tuple(items)]) => Some(Value::List(items.clone())),
        ("tuple", [Value::List(items) | Value::Tuple(items)]) => Some(Value::Tuple(items.clone())),
        ("list", [Value::Str(text)]) => Some(Value::List(
            text.chars()
                .map(|letter| Value::Str(letter.to_string()))
                .collect(),
        )),
        _ => None,
    }
}

fn keys(entries: &[(Value, Value)]) -> Value {
    Value::List(entries.iter().map(|(key, _)| key.clone()).collect())
}

/// A call of a function of the module `math`.
pub(super) fn math(name: &str, arguments: &[Value]) -> Option<Value> {
    let [value] = arguments else {
        return None;
    };
    let whole = |rounded: fn(f64) -> f64| match value.number()? {
        Number::Int(value) => Some(Value::Int(value)),
        Number::Float(value) => (value.abs() < 1e15).then(|| Value::Int(rounded(value) as i128)),
    };
    match name {
        "floor" => whole(f64::floor),
        "ceil" => whole(f64::ceil),
        "trunc" => whole(f64::trunc),
        "fabs" => float(value.number()?.float()?.abs()),
        // Both round the root to the nearest float; a negative number raises.
        "sqrt" => float(value.number()?.float()?.sqrt()),
        _ => None,
    }
}

/// The first of the least or the greatest items, as Python picks it.
fn best(name: &str, items: &[Value]) -> Option<Value> {
    let (first, rest) = items.split_first()?;
    let mut best = first;
    // With one item nothing is compared.
    for item in rest {
        let order = order(item, best)?;
        if (name == "min" && order.is_lt()) || (name == "max" && order.is_gt()) {
            best = item;
        }
    }
    Some(best.clone())
}

/// The ASCII characters `str.strip()` removes.
const SPACE: [char; 10] = [
    ' ', '\t', '\n', '\r', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{1f}',
];

/// A method of a string or a dict that leaves it unchanged.
pub(super) fn method(receiver: &Value, name: &str, arguments: &[Value]) -> Option<Value> {
    if let Value::Dict(entries) = receiver {
        return match (name, arguments) {
            ("keys", []) => Some(keys(entries)),
            ("values", []) => Some(Value::List(
                entries.iter().map(|(_, value)| value.clone()).collect(),
            )),
            ("get", [key]) => Some(entry(entries, key)?.cloned().unwrap_or(Value::None)),
            ("get", [key, default]) => Some(entry(entries, key)?.unwrap_or(default).clone()),
            _ => None,
        };
    }
    let Value::Str(text) = receiver else {
        return None;
    };
    let string = |text: &str| Some(Value::Str(text.to_string()));
    let strings = |parts: Vec<&str>| {
        Some(Value::List(
            parts
                .into_iter()
                .map(|part| Value::Str(part.to_string()))
                .collect(),
        ))
    };
    let kind = |holds: fn(&u8) -> bool| {
        Some(Value::Bool(
            !text.is_empty() && text.as_bytes().iter().all(holds),
        ))
    };
    match (name, arguments) {
        ("lower" | "casefold", []) => string(&text.to_ascii_lowercase()),
        ("upper", []) => string(&text.to_ascii_uppercase()),
        ("count", [Value::Str(part)]) if !part.is_empty() => {
            length(text.matches(part.as_str()).count())
        }
        ("zfill", [Value::Int(width)]) => {
            let missing = usize::try_from(*width)
                .unwrap_or(0)
                .saturating_sub(text.len());
            let signed = usize::from(text.starts_with(['-', '+']));
            let (sign, digits) = text.split_at_checked(signed)?;
            (missing <= MAX_SIZE)
                .then(|| Value::Str(format!("{sign}{}{digits}", "0".repeat(missing))))
        }
        ("strip", []) => string(text.trim_matches(SPACE)),
        ("lstrip", []) => string(text.trim_start_matches(SPACE)),
        ("rstrip", []) => string(text.trim_end_matches(SPACE)),
        ("startswith", [Value::Str(part)]) => Some(Value::Bool(text.starts_with(part.as_str()))),
        ("endswith", [Value::Str(part)]) => Some(Value::Bool(text.ends_with(part.as_str()))),
        ("replace", [Value::Str(old), Value::Str(new)]) => {
            // `"".replace("", x)` puts `x` between the characters.
            (!old.is_empty() && text.len().checked_mul(new.len().max(1))? <= MAX_SIZE)
                .then(|| Value::Str(text.replace(old.as_str(), new)))
        }
        ("replace", [Value::Str(old), Value::Str(new), Value::Int(most)]) => {
            let Ok(most) = usize::try_from(*most) else {
                // A negative count replaces them all.
                return method(receiver, name, arguments.get(..2)?);
            };
            (!old.is_empty() && text.len().checked_mul(new.len().max(1))? <= MAX_SIZE)
                .then(|| Value::Str(text.replacen(old.as_str(), new, most)))
        }
        ("split", []) => strings(text.split(SPACE).filter(|part| !part.is_empty()).collect()),
        ("split", [Value::Str(at)]) if !at.is_empty() => strings(text.split(at.as_str()).collect()),
        ("split", [Value::Str(at), Value::Int(most)]) if !at.is_empty() && *most >= 0 => {
            let parts = usize::try_from(*most).ok()?.checked_add(1)?;
            strings(text.splitn(parts, at.as_str()).collect())
        }
        ("join", [Value::List(items) | Value::Tuple(items)]) => {
            let parts = items
                .iter()
                .map(|item| match item {
                    Value::Str(item) => Some(item.as_str()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Value::Str(parts.join(text)))
        }
        ("isdigit" | "isdecimal" | "isnumeric", []) => kind(u8::is_ascii_digit),
        ("isalpha", []) => kind(u8::is_ascii_alphabetic),
        ("isalnum", []) => kind(u8::is_ascii_alphanumeric),
        _ => None,
    }
}
