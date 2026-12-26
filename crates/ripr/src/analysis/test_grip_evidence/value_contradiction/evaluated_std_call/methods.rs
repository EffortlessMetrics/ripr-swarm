//! The std methods [`super`] evaluates. A method, receiver or argument not
//! listed here, and a call that may panic, has no value. Each method is listed
//! only for the receivers std gives it to: anywhere else (`skip` on a slice)
//! the call reaches a trait of the crate, which may sit in another file.

use super::super::wrap_to_width;
use super::{Integer, MAX_LENGTH, StdValue, length, maybe};
use ra_ap_syntax::ast;
use std::cmp::Ordering;

/// An integer used as a count or a position.
pub(super) fn count(value: &StdValue) -> Option<usize> {
    match value {
        StdValue::Int(integer) => usize::try_from(integer.value).ok(),
        _ => None,
    }
}

pub(super) fn compare(op: ast::CmpOp, left: &StdValue, right: &StdValue) -> Option<bool> {
    let order = order(left, right)?;
    Some(match op {
        ast::CmpOp::Eq { negated } => (order == Ordering::Equal) != negated,
        ast::CmpOp::Ord { ordering, strict } => match ordering {
            ast::Ordering::Less => order == Ordering::Less || !strict && order == Ordering::Equal,
            ast::Ordering::Greater => {
                order == Ordering::Greater || !strict && order == Ordering::Equal
            }
        },
    })
}

fn order(left: &StdValue, right: &StdValue) -> Option<Ordering> {
    match (left, right) {
        (StdValue::Int(left), StdValue::Int(right)) => Some(left.value.cmp(&right.value)),
        (StdValue::Bool(left), StdValue::Bool(right)) => Some(left.cmp(right)),
        (StdValue::Char(left), StdValue::Char(right)) => Some(left.cmp(right)),
        (StdValue::Text(left), StdValue::Text(right)) => Some(left.cmp(right)),
        _ => None,
    }
}

/// The constructors and conversions read by path.
pub(super) fn standard_call(callee: &str, arguments: Vec<StdValue>) -> Option<StdValue> {
    let mut arguments = arguments.into_iter();
    match (callee, arguments.next(), arguments.next()) {
        ("Some", Some(value), None) => Some(maybe(Some(value))),
        ("Ok", Some(value), None) => Some(StdValue::Outcome(true, Box::new(value))),
        ("Err", Some(value), None) => Some(StdValue::Outcome(false, Box::new(value))),
        ("String::from", Some(value @ StdValue::Text(_)), None) => Some(value),
        ("String::from", Some(StdValue::Char(value)), None) => {
            Some(StdValue::Text(value.to_string()))
        }
        ("String::new", None, None) => Some(StdValue::Text(String::new())),
        ("Vec::new", None, None) => Some(StdValue::List(Vec::new())),
        _ => None,
    }
}

/// `collect::<Vec<_>>()`, `sum::<i32>()` and the like.
pub(super) fn with_type_argument(
    name: &str,
    receiver: StdValue,
    generics: &ast::GenericArgList,
) -> Option<StdValue> {
    let StdValue::Iter(items) = receiver else {
        return None;
    };
    let mut arguments = generics.generic_args();
    let (Some(ast::GenericArg::TypeArg(argument)), None) = (arguments.next(), arguments.next())
    else {
        return None;
    };
    let shape = super::Shape::of(&argument.ty()?);
    match (name, shape) {
        ("collect", Some(shape @ (super::Shape::Text | super::Shape::List(_, None)))) => {
            shape.hold(StdValue::Collected(items))
        }
        ("collect", _) => Some(StdValue::Collected(items)),
        ("sum" | "product", Some(shape @ super::Shape::Int(_))) => {
            // Every step of the reduction is held to its type, not only the end.
            let items = items
                .into_iter()
                .map(|item| shape.hold(item))
                .collect::<Option<Vec<_>>>()?;
            shape.hold(method_value(name, StdValue::Iter(items), Vec::new())?)
        }
        _ => None,
    }
}

/// Whether `name` on `receiver` takes a function this module applies.
pub(super) fn takes_function(name: &str, receiver: &StdValue) -> bool {
    match receiver {
        StdValue::Iter(_) => matches!(
            name,
            "map"
                | "filter"
                | "filter_map"
                | "take_while"
                | "skip_while"
                | "position"
                | "any"
                | "all"
                | "find"
        ),
        StdValue::Maybe(_) => matches!(name, "map" | "and_then"),
        _ => false,
    }
}

/// `receiver.name(function)`. The function is pure, so running it on items a
/// lazy iterator would never reach changes nothing; one of them that has no
/// value leaves the call unread.
pub(super) fn with_function(
    name: &str,
    receiver: StdValue,
    function: impl Fn(StdValue) -> Option<StdValue>,
) -> Option<StdValue> {
    let items = match receiver {
        StdValue::Iter(items) => items,
        StdValue::Maybe(None) => return Some(maybe(None)),
        StdValue::Maybe(Some(item)) => {
            let value = function(*item)?;
            return match (name, value) {
                ("map", value) => Some(maybe(Some(value))),
                ("and_then", value @ StdValue::Maybe(_)) => Some(value),
                _ => None,
            };
        }
        _ => return None,
    };
    let results = items
        .iter()
        .map(|item| function(item.clone()))
        .collect::<Option<Vec<_>>>()?;
    if name == "map" {
        return Some(StdValue::Iter(results));
    }
    if name == "filter_map" {
        return results
            .into_iter()
            .filter_map(|result| match result {
                StdValue::Maybe(value) => value.map(|value| Some(*value)),
                _ => Some(None),
            })
            .collect::<Option<Vec<_>>>()
            .map(StdValue::Iter);
    }
    let holds = results
        .into_iter()
        .map(|result| match result {
            StdValue::Bool(holds) => Some(holds),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let first = |wanted: bool| holds.iter().position(|holds| *holds == wanted);
    let run = first(false).unwrap_or(items.len());
    match name {
        "filter" => Some(StdValue::Iter(
            items
                .into_iter()
                .zip(&holds)
                .filter_map(|(item, holds)| holds.then_some(item))
                .collect(),
        )),
        "take_while" => Some(StdValue::Iter(items.into_iter().take(run).collect())),
        "skip_while" => Some(StdValue::Iter(items.into_iter().skip(run).collect())),
        "any" => Some(StdValue::Bool(first(true).is_some())),
        "all" => Some(StdValue::Bool(first(false).is_none())),
        "find" => Some(maybe(first(true).and_then(|at| items.get(at).cloned()))),
        "position" => match first(true) {
            Some(at) => length(at).map(|at| maybe(Some(at))),
            None => Some(maybe(None)),
        },
        _ => None,
    }
}

pub(super) fn method_value(
    name: &str,
    receiver: StdValue,
    arguments: Vec<StdValue>,
) -> Option<StdValue> {
    if arguments.is_empty() && matches!(name, "clone" | "to_owned") {
        return (!matches!(receiver, StdValue::Collected(_))).then_some(receiver);
    }
    match receiver {
        StdValue::Int(integer) => integer_method(name, integer, &arguments),
        StdValue::Text(text) => text_method(name, text, &arguments),
        StdValue::List(items) => list_method(name, items, &arguments),
        StdValue::Iter(items) => iterator_method(name, items, arguments),
        StdValue::Maybe(value) => maybe_method(name, value.map(|value| *value), arguments),
        StdValue::Char(character) => character_method(name, character, &arguments),
        StdValue::Bool(value) if name == "to_string" && arguments.is_empty() => {
            Some(StdValue::Text(value.to_string()))
        }
        _ => None,
    }
}

/// The exact result of an operation, before any width.
fn exact(operation: &str, left: i128, right: i128) -> Option<i128> {
    match operation {
        "add" => left.checked_add(right),
        "sub" => left.checked_sub(right),
        "mul" => left.checked_mul(right),
        "div" => left.checked_div(right),
        "rem" => left.checked_rem(right),
        "div_euclid" => left.checked_div_euclid(right),
        "rem_euclid" => left.checked_rem_euclid(right),
        "pow" => left.checked_pow(u32::try_from(right).ok()?),
        _ => None,
    }
}

fn integer_method(name: &str, integer: Integer, arguments: &[StdValue]) -> Option<StdValue> {
    let Integer { value, ty } = integer;
    let typed = |value: i128| Integer::new(value, ty).map(StdValue::Int);
    let argument = |argument: &StdValue| match argument {
        // An exponent has its own type; every other argument has the
        // receiver's.
        StdValue::Int(given)
            if name.ends_with("pow") || given.ty.is_none() || ty.is_none() || given.ty == ty =>
        {
            Some(given.value)
        }
        _ => None,
    };
    match arguments {
        [] => match name {
            "to_string" => Some(StdValue::Text(value.to_string())),
            "abs" if ty.is_none_or(|ty| ty.starts_with('i')) => typed(value.checked_abs()?),
            _ => None,
        },
        [low, high] if name == "clamp" => {
            let (low, high) = (argument(low)?, argument(high)?);
            (low <= high).then(|| typed(value.clamp(low, high)))?
        }
        [other] => {
            let other = argument(other)?;
            match name {
                "min" => return typed(value.min(other)),
                "max" => return typed(value.max(other)),
                "pow" => return typed(exact(name, value, other)?),
                "div_euclid" | "rem_euclid" if other != -1 => {
                    return typed(exact(name, value, other)?);
                }
                _ => {}
            }
            let (mode, operation) = name.split_once('_')?;
            let ty = ty?;
            let (low, high) = Integer::range(ty)?;
            let fits = |value: i128| (low..=high).contains(&value);
            // The width of a pointer-sized type is not known, so what such a
            // result overflows to is not either.
            let pointer_sized = matches!(ty, "usize" | "isize");
            let divides = matches!(operation, "div" | "rem" | "div_euclid" | "rem_euclid");
            if mode == "checked" && divides && other == 0 {
                return Some(maybe(None));
            }
            // `MIN % -1` is 0 by value and still refused by `checked_rem`.
            if divides && other == -1 {
                return None;
            }
            // Std saturates no remainder and no Euclidean division.
            if mode == "saturating" && divides && operation != "div" {
                return None;
            }
            let result = exact(operation, value, other)?;
            match mode {
                "checked" if fits(result) => Some(maybe(Some(typed(result)?))),
                "wrapping" | "saturating" if fits(result) => typed(result),
                _ if pointer_sized && !(result < 0 && ty == "usize") => None,
                "checked" => Some(maybe(None)),
                "saturating" => typed(result.clamp(low, high)),
                "wrapping" if !pointer_sized => typed(wrap_to_width(result, low, high)),
                _ => None,
            }
        }
        _ => None,
    }
}

fn character_method(name: &str, character: char, arguments: &[StdValue]) -> Option<StdValue> {
    match (name, arguments) {
        ("to_string", []) => Some(StdValue::Text(character.to_string())),
        ("is_whitespace", []) => Some(StdValue::Bool(character.is_whitespace())),
        ("is_alphabetic", []) => Some(StdValue::Bool(character.is_alphabetic())),
        ("is_numeric", []) => Some(StdValue::Bool(character.is_numeric())),
        ("is_alphanumeric", []) => Some(StdValue::Bool(character.is_alphanumeric())),
        ("is_ascii_digit", []) => Some(StdValue::Bool(character.is_ascii_digit())),
        ("to_digit", [radix]) => {
            let radix = u32::try_from(count(radix)?).ok()?;
            if !(2..=36).contains(&radix) {
                return None;
            }
            let digit = character.to_digit(radix).map(i128::from);
            Some(maybe(digit.map(|value| {
                StdValue::Int(Integer {
                    value,
                    ty: Some("u32"),
                })
            })))
        }
        _ => None,
    }
}

fn texts<'t>(items: impl Iterator<Item = &'t str>) -> Option<StdValue> {
    Some(StdValue::Iter(
        items.map(|item| StdValue::Text(item.to_string())).collect(),
    ))
}

fn text_method(name: &str, text: String, arguments: &[StdValue]) -> Option<StdValue> {
    let owned = |text: &str| Some(StdValue::Text(text.to_string()));
    let found = |text: Option<&str>| Some(maybe(text.map(|text| StdValue::Text(text.to_string()))));
    let at = |position: Option<usize>| match position {
        Some(position) => length(position).map(|position| maybe(Some(position))),
        None => Some(maybe(None)),
    };
    let halves = |halves: Option<(&str, &str)>| {
        Some(maybe(halves.map(|(left, right)| {
            StdValue::Tuple(vec![
                StdValue::Text(left.to_string()),
                StdValue::Text(right.to_string()),
            ])
        })))
    };
    // A character and the text that holds only it match the same places.
    let pattern = |value: &StdValue| match value {
        StdValue::Text(text) => Some(text.clone()),
        StdValue::Char(character) => Some(character.to_string()),
        _ => None,
    };
    match arguments {
        [] => match name {
            "to_string" | "as_str" | "into" | "as_ref" => Some(StdValue::Text(text)),
            "len" => length(text.len()),
            "is_empty" => Some(StdValue::Bool(text.is_empty())),
            "trim" => owned(text.trim()),
            "trim_start" => owned(text.trim_start()),
            "trim_end" => owned(text.trim_end()),
            "to_uppercase" => Some(StdValue::Text(text.to_uppercase())),
            "to_lowercase" => Some(StdValue::Text(text.to_lowercase())),
            "to_ascii_uppercase" => Some(StdValue::Text(text.to_ascii_uppercase())),
            "to_ascii_lowercase" => Some(StdValue::Text(text.to_ascii_lowercase())),
            "chars" => Some(StdValue::Iter(text.chars().map(StdValue::Char).collect())),
            "lines" => texts(text.lines()),
            "split_whitespace" => texts(text.split_whitespace()),
            _ => None,
        },
        [StdValue::Int(_)] if name == "repeat" => {
            let times = count(arguments.first()?)?;
            (text.len().checked_mul(times)? <= MAX_LENGTH)
                .then(|| StdValue::Text(text.repeat(times)))
        }
        [StdValue::Char(character)] if name == "trim_matches" => {
            owned(text.trim_matches(*character))
        }
        [wanted] => {
            let wanted = &*pattern(wanted)?;
            match name {
                "contains" => Some(StdValue::Bool(text.contains(wanted))),
                "starts_with" => Some(StdValue::Bool(text.starts_with(wanted))),
                "ends_with" => Some(StdValue::Bool(text.ends_with(wanted))),
                "find" => at(text.find(wanted)),
                "rfind" => at(text.rfind(wanted)),
                "split" => texts(text.split(wanted)),
                "rsplit" => texts(text.rsplit(wanted)),
                "split_terminator" => texts(text.split_terminator(wanted)),
                "split_inclusive" => texts(text.split_inclusive(wanted)),
                "matches" => texts(text.matches(wanted)),
                "split_once" => halves(text.split_once(wanted)),
                "rsplit_once" => halves(text.rsplit_once(wanted)),
                "strip_prefix" => found(text.strip_prefix(wanted)),
                "strip_suffix" => found(text.strip_suffix(wanted)),
                "trim_start_matches" => owned(text.trim_start_matches(wanted)),
                "trim_end_matches" => owned(text.trim_end_matches(wanted)),
                "eq_ignore_ascii_case" => Some(StdValue::Bool(text.eq_ignore_ascii_case(wanted))),
                _ => None,
            }
        }
        [limit @ StdValue::Int(_), wanted] => {
            let (limit, wanted) = (count(limit)?, &*pattern(wanted)?);
            match name {
                "splitn" => texts(text.splitn(limit, wanted)),
                "rsplitn" => texts(text.rsplitn(limit, wanted)),
                _ => None,
            }
        }
        [wanted, StdValue::Text(with)] if name == "replace" => {
            Some(StdValue::Text(text.replace(&*pattern(wanted)?, with)))
        }
        [wanted, StdValue::Text(with), times] if name == "replacen" => Some(StdValue::Text(
            text.replacen(&*pattern(wanted)?, with, count(times)?),
        )),
        _ => None,
    }
}

/// The items as one text: what `concat` and a collect into `String` build.
pub(super) fn concatenated(items: &[StdValue]) -> Option<String> {
    items
        .iter()
        .map(|item| match item {
            StdValue::Text(text) => Some(text.clone()),
            StdValue::Char(character) => Some(character.to_string()),
            _ => None,
        })
        .collect()
}

/// What std gives a slice, an array or a `Vec`.
fn list_method(name: &str, items: Vec<StdValue>, arguments: &[StdValue]) -> Option<StdValue> {
    match arguments {
        [] => match name {
            "iter" | "into_iter" => Some(StdValue::Iter(items)),
            "to_vec" | "as_slice" | "as_ref" => Some(StdValue::List(items)),
            "len" => length(items.len()),
            "is_empty" => Some(StdValue::Bool(items.is_empty())),
            "first" => Some(maybe(items.into_iter().next())),
            "last" => Some(maybe(items.into_iter().next_back())),
            "concat" => items
                .iter()
                .all(|item| matches!(item, StdValue::Text(_)))
                .then(|| concatenated(&items))?
                .map(StdValue::Text),
            _ => None,
        },
        [item] if name == "contains" => Some(StdValue::Bool(items.contains(item))),
        [number @ StdValue::Int(_)] => {
            let number = count(number)?;
            let parts: Vec<&[StdValue]> = match name {
                "get" => return Some(maybe(items.into_iter().nth(number))),
                "repeat" => {
                    let total = items.len().checked_mul(number)?;
                    return (total <= MAX_LENGTH).then(|| {
                        StdValue::List(items.iter().cycle().take(total).cloned().collect())
                    });
                }
                "chunks" if number > 0 => items.chunks(number).collect(),
                "windows" if number > 0 => items.windows(number).collect(),
                "chunks_exact" if number > 0 => items.chunks_exact(number).collect(),
                _ => return None,
            };
            Some(StdValue::Iter(
                parts
                    .into_iter()
                    .map(|part| StdValue::List(part.to_vec()))
                    .collect(),
            ))
        }
        [StdValue::Text(between)] if name == "join" => {
            let items = items
                .into_iter()
                .map(|item| match item {
                    StdValue::Text(text) => Some(text),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            Some(StdValue::Text(items.join(between)))
        }
        [StdValue::List(other)] => match name {
            "starts_with" => Some(StdValue::Bool(items.starts_with(other))),
            "ends_with" => Some(StdValue::Bool(items.ends_with(other))),
            _ => None,
        },
        _ => None,
    }
}

/// What std gives an iterator.
fn iterator_method(name: &str, items: Vec<StdValue>, arguments: Vec<StdValue>) -> Option<StdValue> {
    let rest = |items: Vec<StdValue>| Some(StdValue::Iter(items));
    let mut arguments = arguments.into_iter();
    match (arguments.next(), arguments.next()) {
        (None, None) => match name {
            "into_iter" | "copied" | "cloned" => rest(items),
            "collect" => Some(StdValue::Collected(items)),
            "rev" => rest(items.into_iter().rev().collect()),
            "count" => length(items.len()),
            "next" => Some(maybe(items.into_iter().next())),
            "last" | "next_back" => Some(maybe(items.into_iter().next_back())),
            "enumerate" => items
                .into_iter()
                .enumerate()
                .map(|(at, item)| Some(StdValue::Tuple(vec![length(at)?, item])))
                .collect::<Option<Vec<_>>>()
                .map(StdValue::Iter),
            "sum" | "product" => total(name == "sum", &items),
            "min" | "max" => {
                let mut best: Option<StdValue> = None;
                for item in items {
                    let order = match &best {
                        Some(best) => order(&item, best)?,
                        None if order(&item, &item).is_none() => return None,
                        None => Ordering::Equal,
                    };
                    if best.is_none() || (order == Ordering::Less) == (name == "min") {
                        best = Some(item);
                    }
                }
                Some(maybe(best))
            }
            _ => None,
        },
        (Some(number @ StdValue::Int(_)), None) => {
            let number = count(&number)?;
            match name {
                "take" => rest(items.into_iter().take(number).collect()),
                "skip" => rest(items.into_iter().skip(number).collect()),
                "nth" => Some(maybe(items.into_iter().nth(number))),
                "step_by" if number > 0 => rest(items.into_iter().step_by(number).collect()),
                _ => None,
            }
        }
        (Some(StdValue::List(other) | StdValue::Iter(other)), None) => match name {
            "chain" => rest(items.into_iter().chain(other).collect()),
            "zip" => rest(
                items
                    .into_iter()
                    .zip(other)
                    .map(|(left, right)| StdValue::Tuple(vec![left, right]))
                    .collect(),
            ),
            _ => None,
        },
        _ => None,
    }
}

/// The sum or the product of integers, each step inside their type. Items of
/// which none has a known type have no value: where a step overflows is unknown.
fn total(sum: bool, items: &[StdValue]) -> Option<StdValue> {
    let ty = items.iter().find_map(|item| match item {
        StdValue::Int(item) => item.ty,
        _ => None,
    });
    if ty.is_none() && !items.is_empty() {
        return None;
    }
    let mut total = Integer {
        value: i128::from(!sum),
        ty,
    };
    for item in items {
        let StdValue::Int(item) = item else {
            return None;
        };
        let operation = if sum { "add" } else { "mul" };
        total = Integer::new(exact(operation, total.value, item.value)?, ty)?;
    }
    Some(StdValue::Int(total))
}

fn maybe_method(name: &str, value: Option<StdValue>, arguments: Vec<StdValue>) -> Option<StdValue> {
    let mut arguments = arguments.into_iter();
    match (name, arguments.next(), arguments.next()) {
        ("copied" | "cloned" | "as_deref" | "as_ref", None, None) => Some(maybe(value)),
        ("is_some", None, None) => Some(StdValue::Bool(value.is_some())),
        ("is_none", None, None) => Some(StdValue::Bool(value.is_none())),
        ("unwrap", None, None) | ("expect", Some(StdValue::Text(_)), None) => value,
        ("unwrap_or", Some(other), None) => Some(value.unwrap_or(other)),
        ("or", Some(StdValue::Maybe(other)), None) => {
            Some(maybe(value.or(other.map(|other| *other))))
        }
        ("ok_or", Some(error), None) => Some(match value {
            Some(value) => StdValue::Outcome(true, Box::new(value)),
            None => StdValue::Outcome(false, Box::new(error)),
        }),
        _ => None,
    }
}
