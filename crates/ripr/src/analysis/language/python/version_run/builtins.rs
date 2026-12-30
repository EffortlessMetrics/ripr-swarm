//! The operators, functions and methods [`super`] reads.

use super::{MAX_SIZE, Number, Value, entry, formats, gathered, letters, texts};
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
        (ast::Operator::BitOr, Value::Dict(left), Value::Dict(right)) => {
            let mut merged = left.clone();
            gathered::merge(&mut merged, right.clone())?;
            return Some(Value::Dict(merged));
        }
        (_, Value::Set(left), Value::Set(right)) => return gathered::combined(op, left, right),
        (_, Value::Bool(left), Value::Bool(right)) => match op {
            ast::Operator::BitAnd => return Some(Value::Bool(left & right)),
            ast::Operator::BitOr => return Some(Value::Bool(left | right)),
            ast::Operator::BitXor => return Some(Value::Bool(left ^ right)),
            _ => {}
        },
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
                ast::Operator::BitAnd => left & right,
                ast::Operator::BitOr => left | right,
                ast::Operator::BitXor => left ^ right,
                ast::Operator::LShift => {
                    let by = u32::try_from(right).ok().filter(|by| *by < 100)?;
                    left.checked_mul(1 << by)?
                }
                ast::Operator::RShift => left >> u32::try_from(right).ok()?.min(127),
                ast::Operator::MatMult => return None,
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
    if let (Value::Set(left), Value::Set(right)) = (left, right) {
        let same_size = left.len() == right.len();
        match op {
            ast::CmpOp::LtE => return gathered::within(left, right),
            ast::CmpOp::GtE => return gathered::within(right, left),
            ast::CmpOp::Lt => return Some(!same_size && gathered::within(left, right)?),
            ast::CmpOp::Gt => return Some(!same_size && gathered::within(right, left)?),
            _ => {}
        }
    }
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
        // Python hashes the value, and raises for a list.
        (Value::Set(items), value) if !value.holds_container() => gathered::has(items, value),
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

/// Whether the built-in `name`, given `more` further arguments, reads each
/// item of its first one and nothing else about it.
pub(super) fn walks(name: &str, more: usize) -> bool {
    match name {
        "list" | "tuple" | "sorted" | "any" | "all" | "min" | "max" | "set" | "dict" => more == 0,
        "sum" => more <= 1,
        _ => false,
    }
}

/// The items of `range(...)`.
pub(super) fn range(bounds: &[Value]) -> Option<Vec<Value>> {
    let (start, stop, step) = match bounds {
        [Value::Int(stop)] => (0, *stop, 1),
        [Value::Int(start), Value::Int(stop)] => (*start, *stop, 1),
        [Value::Int(start), Value::Int(stop), Value::Int(step)] if *step != 0 => {
            (*start, *stop, *step)
        }
        _ => return None,
    };
    let mut items = Vec::new();
    let mut at = start;
    while (step > 0 && at < stop) || (step < 0 && at > stop) {
        if items.len() >= MAX_SIZE {
            return None;
        }
        items.push(Value::Int(at));
        at = at.checked_add(step)?;
    }
    Some(items)
}

/// The items of `enumerate(...)`, `zip(...)` and `reversed(...)`.
pub(super) fn paired(name: &str, walked: Vec<Value>) -> Option<Vec<Value>> {
    let items = |value: Value| match value {
        Value::List(items) | Value::Tuple(items) => Some(items),
        Value::Str(text) => Some(letters(&text)),
        Value::Dict(entries) => Some(entries.into_iter().map(|(key, _)| key).collect()),
        _ => None,
    };
    match name {
        "enumerate" => {
            let mut walked = walked.into_iter();
            let each = items(walked.next()?)?;
            let first = match (walked.next(), walked.next()) {
                (None, _) => 0,
                (Some(Value::Int(first)), None) => first,
                _ => return None,
            };
            (first..)
                .zip(each)
                .map(|(at, item)| Some(Value::Tuple(vec![Value::Int(at), item])))
                .collect()
        }
        "zip" => {
            let columns = walked.into_iter().map(items).collect::<Option<Vec<_>>>()?;
            let rows = columns.iter().map(Vec::len).min().unwrap_or(0);
            Some(
                (0..rows)
                    .map(|row| {
                        Value::Tuple(
                            columns
                                .iter()
                                .filter_map(|column| column.get(row).cloned())
                                .collect(),
                        )
                    })
                    .collect(),
            )
        }
        "reversed" => {
            let [value]: [Value; 1] = walked.try_into().ok()?;
            let mut each = items(value)?;
            each.reverse();
            Some(each)
        }
        _ => None,
    }
}

/// A call of a built-in function.
pub(super) fn function(name: &str, arguments: &[Value]) -> Option<Value> {
    // Their answers are the same for each order of the items.
    if let [Value::Set(items)] = arguments
        && matches!(name, "sorted" | "any" | "all" | "min" | "max" | "sum")
    {
        return function(name, &[Value::Tuple(items.clone())]);
    }
    // A dict hands out its keys.
    if let [Value::Dict(entries)] = arguments
        && matches!(name, "sorted" | "list" | "tuple" | "min" | "max")
    {
        let keys = entries.iter().map(|(key, _)| key.clone()).collect();
        return function(name, &[Value::Tuple(keys)]);
    }
    match (name, arguments) {
        ("len", [Value::Set(items)]) => length(items.len()),
        ("set", []) => Some(Value::Set(Vec::new())),
        ("set", [Value::List(items) | Value::Tuple(items) | Value::Set(items)]) => {
            gathered::set(items.clone())
        }
        ("set", [Value::Str(text)]) => gathered::set(letters(text)),
        ("set", [Value::Dict(entries)]) => {
            gathered::set(entries.iter().map(|(key, _)| key.clone()).collect())
        }
        ("dict", []) => Some(Value::Dict(Vec::new())),
        ("dict", [Value::Dict(entries)]) => Some(Value::Dict(entries.clone())),
        ("dict", [Value::List(items) | Value::Tuple(items)]) => gathered::dict(items.clone()),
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
            // `1_000` is a number, `1__0` and `_1` are not.
            bare.split('_')
                .all(|part| !part.is_empty() && part.bytes().all(|digit| digit.is_ascii_digit()))
                .then(|| digits.replace('_', "").parse().ok().map(Value::Int))?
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
        ("min" | "max", [Value::List(items) | Value::Tuple(items)]) => best(name, items, items),
        ("min" | "max", [_, _, ..]) => best(name, arguments, arguments),
        ("round", [Value::Int(value), Value::Int(digits)]) if *digits >= 0 => {
            Some(Value::Int(*value))
        }
        ("round", [Value::Float(value), Value::Int(digits)]) => {
            formats::fixed(*value, usize::try_from(*digits).ok()?)?
                .parse()
                .ok()
                .and_then(float)
        }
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
        ("sorted", [Value::List(items) | Value::Tuple(items)]) => {
            sorted(items, items, false).map(Value::List)
        }
        ("list", [Value::List(items) | Value::Tuple(items)]) => Some(Value::List(items.clone())),
        ("tuple", [Value::List(items) | Value::Tuple(items)]) => Some(Value::Tuple(items.clone())),
        ("list", [Value::Str(text)]) => Some(Value::List(letters(text))),
        ("any" | "all", [Value::List(items) | Value::Tuple(items)]) => {
            Some(Value::Bool(if name == "any" {
                items.iter().any(Value::truth)
            } else {
                items.iter().all(Value::truth)
            }))
        }
        _ => None,
    }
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

/// The items in the order of their `keys`. Equal ones keep their places, also
/// where the order is reversed.
pub(super) fn sorted(items: &[Value], keys: &[Value], reversed: bool) -> Option<Vec<Value>> {
    let mut sorted: Vec<(&Value, &Value)> = Vec::new();
    for (item, key) in items.iter().zip(keys) {
        let mut at = sorted.len();
        for (position, (_, known)) in sorted.iter().enumerate() {
            let order = order(key, known)?;
            if (reversed && order.is_gt()) || (!reversed && order.is_lt()) {
                at = at.min(position);
            }
        }
        sorted.insert(at, (item, key));
    }
    Some(sorted.into_iter().map(|(item, _)| item.clone()).collect())
}

/// The first item with the least or the greatest key, as Python picks it.
pub(super) fn best(name: &str, items: &[Value], keys: &[Value]) -> Option<Value> {
    let mut each = items.iter().zip(keys);
    let mut best = each.next()?;
    // With one item nothing is compared.
    for (item, key) in each {
        let order = order(key, best.1)?;
        if (name == "min" && order.is_lt()) || (name == "max" && order.is_gt()) {
            best = (item, key);
        }
    }
    Some(best.0.clone())
}

/// The ASCII characters `str.strip()` removes.
pub(super) const SPACE: [char; 10] = [
    ' ', '\t', '\n', '\r', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{1f}',
];

/// A method of a string or a dict that leaves it unchanged.
pub(super) fn method(receiver: &Value, name: &str, arguments: &[Value]) -> Option<Value> {
    if let Value::Dict(entries) = receiver {
        return match (name, arguments) {
            ("get", [key]) => Some(entry(entries, key)?.cloned().unwrap_or(Value::None)),
            ("get", [key, default]) => Some(entry(entries, key)?.unwrap_or(default).clone()),
            ("copy", []) => Some(receiver.clone()),
            _ => None,
        };
    }
    if let Value::Set(items) = receiver {
        return gathered::method(items, name, arguments);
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
        ("capitalize", []) => {
            let lower = text.to_ascii_lowercase();
            let (first, rest) = lower.split_at_checked(1).unwrap_or(("", ""));
            string(&format!("{}{rest}", first.to_ascii_uppercase()))
        }
        ("strip", []) => string(text.trim_matches(SPACE)),
        ("lstrip", []) => string(text.trim_start_matches(SPACE)),
        ("rstrip", []) => string(text.trim_end_matches(SPACE)),
        ("strip" | "lstrip" | "rstrip", [Value::Str(set)]) => {
            let set: Vec<char> = set.chars().collect();
            string(match name {
                "strip" => text.trim_matches(set.as_slice()),
                "lstrip" => text.trim_start_matches(set.as_slice()),
                _ => text.trim_end_matches(set.as_slice()),
            })
        }
        ("removeprefix", [Value::Str(part)]) => {
            string(text.strip_prefix(part.as_str()).unwrap_or(text))
        }
        ("removesuffix", [Value::Str(part)]) => {
            string(text.strip_suffix(part.as_str()).unwrap_or(text))
        }
        ("startswith" | "endswith", [parts]) => {
            let matches = |part: &Value| match part {
                Value::Str(part) if name == "startswith" => Some(text.starts_with(part.as_str())),
                Value::Str(part) => Some(text.ends_with(part.as_str())),
                _ => None,
            };
            match parts {
                Value::Tuple(parts) => {
                    let mut any = false;
                    for part in parts {
                        any |= matches(part)?;
                    }
                    Some(Value::Bool(any))
                }
                part => matches(part).map(Value::Bool),
            }
        }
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
        ("partition" | "rpartition", [Value::Str(at)]) if !at.is_empty() => {
            let found = if name == "partition" {
                text.split_once(at.as_str())
            } else {
                text.rsplit_once(at.as_str())
            };
            let (left, middle, right) = match found {
                Some((left, right)) => (left, at.as_str(), right),
                None if name == "partition" => (text.as_str(), "", ""),
                None => ("", "", text.as_str()),
            };
            Some(Value::Tuple(
                [left, middle, right]
                    .map(|part| Value::Str(part.to_string()))
                    .to_vec(),
            ))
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
        ("find" | "rfind", [Value::Str(part)]) => {
            let found = if name == "find" {
                text.find(part.as_str())
            } else {
                text.rfind(part.as_str())
            };
            match found {
                Some(at) => length(at),
                None => Some(Value::Int(-1)),
            }
        }
        ("count", [Value::Str(part)]) if !part.is_empty() => {
            length(text.matches(part.as_str()).count())
        }
        ("isdigit" | "isdecimal" | "isnumeric", []) => kind(u8::is_ascii_digit),
        ("isalpha", []) => kind(u8::is_ascii_alphabetic),
        ("isalnum", []) => kind(u8::is_ascii_alphanumeric),
        ("zfill", [Value::Int(width)]) if !text.starts_with(['-', '+']) => {
            let width = usize::try_from(*width).ok()?;
            (width <= MAX_SIZE).then(|| Value::Str(format!("{text:0>width$}")))
        }
        _ => texts::method(text, name, arguments),
    }
}
