//! The string, array, regular-expression and global functions the version
//! reader knows. Each follows JavaScript on the inputs it accepts and gives
//! `None` for the rest.

use super::interpreter::Run;
use super::values::{Value, listed_in_order, text, whole};
use std::rc::Rc;

/// `Number.MAX_SAFE_INTEGER`.
const SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// The longest array the reader builds.
const ITEM_LIMIT: usize = 2_000;

fn argument<'a>(args: &[Value<'a>], at: usize) -> Value<'a> {
    args.get(at).cloned().unwrap_or(Value::Undefined)
}

fn number_at(args: &[Value<'_>], at: usize) -> Option<f64> {
    match args.get(at)? {
        Value::Num(number) if !number.is_nan() => Some(*number),
        _ => None,
    }
}

/// A `slice`-style position: negative counts from the end, then clamped.
fn relative(args: &[Value<'_>], at: usize, length: usize, missing: usize) -> Option<usize> {
    if matches!(args.get(at), None | Some(Value::Undefined)) {
        return Some(missing);
    }
    let position = number_at(args, at)?.trunc();
    let position = if position < 0.0 {
        (length as f64 + position).max(0.0)
    } else {
        position.min(length as f64)
    };
    Some(whole(position))
}

/// A `substring`-style position: a negative one is zero.
fn clamped(args: &[Value<'_>], at: usize, length: usize, missing: usize) -> Option<usize> {
    if matches!(args.get(at), None | Some(Value::Undefined)) {
        return Some(missing);
    }
    Some(whole(
        number_at(args, at)?.trunc().clamp(0.0, length as f64),
    ))
}

fn found<'a>(at: Option<usize>) -> Value<'a> {
    Value::Num(at.map_or(-1.0, |at| at as f64))
}

pub(super) fn string_member<'a>(value: &str, name: &str) -> Option<Value<'a>> {
    (name == "length").then_some(Value::Num(value.len() as f64))
}

pub(super) fn string_method<'a>(
    run: &mut Run<'a>,
    value: &str,
    name: &str,
    args: &[Value<'a>],
) -> Option<Value<'a>> {
    let length = value.len();
    let needle = |at: usize| match args.get(at) {
        Some(Value::Str(needle)) => Some(needle.clone()),
        _ => None,
    };
    // A second argument moves where the search starts.
    let one = args.len() == 1;
    match name {
        "toLowerCase" => text(value.to_ascii_lowercase()),
        "toUpperCase" => text(value.to_ascii_uppercase()),
        "trim" => text(value.trim_matches(is_space)),
        "trimStart" => text(value.trim_start_matches(is_space)),
        "trimEnd" => text(value.trim_end_matches(is_space)),
        "toString" | "valueOf" if args.is_empty() => text(value),
        "includes" => {
            let from = clamped(args, 1, length, 0)?;
            Some(Value::Bool(value.get(from..)?.contains(&*needle(0)?)))
        }
        "startsWith" => {
            let from = clamped(args, 1, length, 0)?;
            Some(Value::Bool(value.get(from..)?.starts_with(&*needle(0)?)))
        }
        "endsWith" => {
            let to = clamped(args, 1, length, length)?;
            Some(Value::Bool(value.get(..to)?.ends_with(&*needle(0)?)))
        }
        "indexOf" if one => Some(found(value.find(&*needle(0)?))),
        "lastIndexOf" if one => Some(found(value.rfind(&*needle(0)?))),
        "slice" => {
            let from = relative(args, 0, length, 0)?;
            let to = relative(args, 1, length, length)?;
            text(value.get(from..to.max(from))?)
        }
        "substring" => {
            let from = clamped(args, 0, length, 0)?;
            let to = clamped(args, 1, length, length)?;
            text(value.get(from.min(to)..from.max(to))?)
        }
        "charAt" => {
            let at = clamped_index(args)?;
            text(at.and_then(|at| value.get(at..at + 1)).unwrap_or(""))
        }
        "charCodeAt" => {
            let at = clamped_index(args)?;
            Some(Value::Num(
                at.and_then(|at| value.as_bytes().get(at))
                    .map_or(f64::NAN, |byte| f64::from(*byte)),
            ))
        }
        "at" => {
            let at = number_at(args, 0)?.trunc();
            let at = if at < 0.0 { at + length as f64 } else { at };
            if at < 0.0 {
                return Some(Value::Undefined);
            }
            value
                .get(whole(at)..whole(at) + 1)
                .map_or(Some(Value::Undefined), text)
        }
        "concat" => {
            let mut whole = value.to_string();
            for argument in args {
                whole.push_str(&argument.to_text()?);
            }
            text(whole)
        }
        "repeat" if one => {
            let times = number_at(args, 0)?;
            if times < 0.0 || times * length as f64 > ITEM_LIMIT as f64 {
                return None;
            }
            text(value.repeat(whole(times)))
        }
        "padStart" | "padEnd" => {
            let wanted = number_at(args, 0)?;
            if wanted > ITEM_LIMIT as f64 {
                return None;
            }
            let wanted = whole(wanted.max(0.0));
            let filler = match args.get(1) {
                None | Some(Value::Undefined) => Rc::from(" "),
                _ => needle(1)?,
            };
            if wanted <= length || filler.is_empty() {
                return text(value);
            }
            let padding: String = filler.chars().cycle().take(wanted - length).collect();
            text(if name == "padStart" {
                padding + value
            } else {
                value.to_string() + &padding
            })
        }
        "split" => {
            let limit = match args.get(1) {
                None | Some(Value::Undefined) => ITEM_LIMIT + 1,
                Some(_) => {
                    let limit = number_at(args, 1)?;
                    if !(0.0..=1e6).contains(&limit) {
                        return None;
                    }
                    whole(limit)
                }
            };
            let mut parts: Vec<String> = match args.first() {
                None | Some(Value::Undefined) => vec![value.to_string()],
                Some(Value::Str(separator)) if separator.is_empty() => {
                    value.chars().map(String::from).collect()
                }
                Some(Value::Str(separator)) => {
                    value.split(&**separator).map(String::from).collect()
                }
                Some(Value::Regex(pattern)) => {
                    // A captured group is put into the result; an empty
                    // match follows its own rules.
                    if pattern.captures > 0 || value.is_empty() {
                        return None;
                    }
                    let mut parts = Vec::new();
                    let mut from = 0;
                    for (start, end) in pattern.matches(value, true)? {
                        if start == end {
                            return None;
                        }
                        parts.push(value.get(from..start)?.to_string());
                        from = end;
                    }
                    parts.push(value.get(from..)?.to_string());
                    parts
                }
                Some(_) => return None,
            };
            parts.truncate(limit);
            if parts.len() > ITEM_LIMIT {
                return None;
            }
            let parts: Option<Vec<Value<'a>>> = parts.into_iter().map(text).collect();
            Some(Value::array(parts?))
        }
        // A match with `g` is a list of texts; without it, the whole match
        // and then its groups. `index`, `input` and `groups` are not modelled.
        "match" if args.len() == 1 => {
            let Value::Regex(pattern) = args.first()? else {
                return None;
            };
            let parts: Option<Vec<Value<'a>>> = if pattern.global {
                let found = pattern.matches(value, true)?;
                if found.is_empty() || found.len() > ITEM_LIMIT {
                    return found.is_empty().then_some(Value::Null);
                }
                found
                    .into_iter()
                    .map(|(start, end)| text(value.get(start..end)?))
                    .collect()
            } else {
                let Some((whole, groups)) = pattern.capture(value, 0)? else {
                    return Some(Value::Null);
                };
                std::iter::once(Some(whole))
                    .chain(groups)
                    .map(|part| match part {
                        Some((start, end)) => text(value.get(start..end)?),
                        None => Some(Value::Undefined),
                    })
                    .collect()
            };
            Some(Value::array(parts?))
        }
        "replace" | "replaceAll" if args.len() == 2 => {
            let matches = match args.first()? {
                Value::Str(needle) if needle.is_empty() => return None,
                Value::Str(needle) if name == "replace" => value
                    .find(&**needle)
                    .map(|at| (at, at + needle.len()))
                    .into_iter()
                    .collect(),
                Value::Str(needle) => value
                    .match_indices(&**needle)
                    .map(|(at, _)| (at, at + needle.len()))
                    .collect(),
                Value::Regex(pattern) => {
                    if name == "replaceAll" && !pattern.global {
                        return None;
                    }
                    if pattern.captures > 0 && !matches!(args.get(1), Some(Value::Str(_))) {
                        return None;
                    }
                    pattern.matches(value, pattern.global)?
                }
                _ => return None,
            };
            let mut whole = String::new();
            let mut from = 0;
            for (start, end) in matches {
                let matched = value.get(start..end)?;
                whole.push_str(value.get(from..start)?);
                match args.get(1)? {
                    Value::Str(template) => whole.push_str(&expanded(template, matched)?),
                    by @ Value::Func(_) => {
                        let given = [text(matched)?, Value::Num(start as f64), text(value)?];
                        whole.push_str(&run.call(by, given.to_vec())?.to_text()?);
                    }
                    _ => return None,
                }
                from = end;
            }
            whole.push_str(value.get(from..)?);
            text(whole)
        }
        _ => None,
    }
}

/// A replacement text with `$$` and `$&` read; a group reference is not.
fn expanded(template: &str, matched: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = template;
    while let Some(at) = rest.find('$') {
        out.push_str(rest.get(..at)?);
        match rest.as_bytes().get(at + 1) {
            Some(b'$') => out.push('$'),
            Some(b'&') => out.push_str(matched),
            _ => return None,
        }
        rest = rest.get(at + 2..)?;
    }
    out.push_str(rest);
    Some(out)
}

fn is_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t'..='\r')
}

fn clamped_index(args: &[Value<'_>]) -> Option<Option<usize>> {
    if args.is_empty() {
        return Some(Some(0));
    }
    let at = number_at(args, 0)?.trunc();
    Some((0.0..=1e9).contains(&at).then_some(whole(at)))
}

pub(super) fn array_method<'a>(
    run: &mut Run<'a>,
    items: &Rc<Vec<Value<'a>>>,
    name: &str,
    args: &[Value<'a>],
) -> Option<Value<'a>> {
    let one = args.len() == 1;
    // Most methods pass over a place nothing was written to.
    if !matches!(name, "slice" | "concat" | "fill")
        && items.iter().any(|item| matches!(item, Value::Hole))
    {
        return None;
    }
    let mut test = |item: &Value<'a>, at: usize| {
        let given = vec![
            item.clone(),
            Value::Num(at as f64),
            Value::Arr(items.clone()),
        ];
        run.call(args.first()?, given)
    };
    match name {
        "some" | "every" if one => {
            for (at, item) in items.iter().enumerate() {
                if test(item, at)?.truthy() == (name == "some") {
                    return Some(Value::Bool(name == "some"));
                }
            }
            Some(Value::Bool(name == "every"))
        }
        "find" | "findIndex" if one => {
            for (at, item) in items.iter().enumerate() {
                if test(item, at)?.truthy() {
                    return Some(if name == "find" {
                        item.clone()
                    } else {
                        Value::Num(at as f64)
                    });
                }
            }
            Some(if name == "find" {
                Value::Undefined
            } else {
                Value::Num(-1.0)
            })
        }
        "filter" if one => {
            let mut kept = Vec::new();
            for (at, item) in items.iter().enumerate() {
                if test(item, at)?.truthy() {
                    kept.push(item.clone());
                }
            }
            Some(Value::array(kept))
        }
        "map" | "flatMap" if one => {
            let mut mapped = Vec::new();
            for (at, item) in items.iter().enumerate() {
                match test(item, at)? {
                    Value::Arr(inner) if name == "flatMap" => mapped.extend(inner.iter().cloned()),
                    value => mapped.push(value),
                }
            }
            (mapped.len() <= ITEM_LIMIT).then(|| Value::array(mapped))
        }
        "reduce" => {
            let mut rest = items.iter().enumerate();
            let mut total = match args.get(1) {
                Some(start) => start.clone(),
                None => rest.next()?.1.clone(),
            };
            for (at, item) in rest {
                total = run.call(
                    args.first()?,
                    vec![
                        total,
                        item.clone(),
                        Value::Num(at as f64),
                        Value::Arr(items.clone()),
                    ],
                )?;
            }
            Some(total)
        }
        "includes" | "indexOf" if one => {
            let mut at = None;
            for (index, item) in items.iter().enumerate() {
                let wanted = args.first()?;
                let same = (name == "includes" && item.kind() == "number" && item.same(wanted))
                    || item.strictly_equals(wanted)?;
                if same {
                    at = Some(index);
                    break;
                }
            }
            Some(if name == "includes" {
                Value::Bool(at.is_some())
            } else {
                found(at)
            })
        }
        "join" | "toString" => {
            let separator = match args.first() {
                None | Some(Value::Undefined) => Rc::from(","),
                Some(Value::Str(separator)) => separator.clone(),
                Some(_) => return None,
            };
            let mut parts = Vec::new();
            for item in items.iter() {
                parts.push(if item.nullish() {
                    String::new()
                } else {
                    item.to_text()?
                });
            }
            text(parts.join(&separator))
        }
        "slice" => {
            let from = relative(args, 0, items.len(), 0)?;
            let to = relative(args, 1, items.len(), items.len())?;
            Some(Value::array(items.get(from..to.max(from))?.to_vec()))
        }
        // What a new array gives up; nothing reads what stays in it.
        "splice" if one => {
            let from = relative(args, 0, items.len(), 0)?;
            Some(Value::array(items.get(from..)?.to_vec()))
        }
        "at" if one => {
            let at = number_at(args, 0)?.trunc();
            let at = if at < 0.0 {
                at + items.len() as f64
            } else {
                at
            };
            Some(if at < 0.0 {
                Value::Undefined
            } else {
                items.get(whole(at)).cloned().unwrap_or(Value::Undefined)
            })
        }
        "concat" => {
            let mut joined = items.to_vec();
            for argument in args {
                match argument {
                    Value::Arr(more) => joined.extend(more.iter().cloned()),
                    other => joined.push(other.clone()),
                }
            }
            (joined.len() <= ITEM_LIMIT).then(|| Value::array(joined))
        }
        "flat" => {
            let depth = if args.is_empty() {
                1.0
            } else {
                number_at(args, 0)?
            };
            let mut out = Vec::new();
            flatten(items, depth, &mut out);
            (out.len() <= ITEM_LIMIT).then(|| Value::array(out))
        }
        // Only on an array just made; the caller checks that.
        "fill" if one => Some(Value::array(vec![argument(args, 0); items.len()])),
        "toReversed" => Some(Value::array(items.iter().rev().cloned().collect())),
        "toSorted" => sorted(run, items, args),
        _ => None,
    }
}

fn flatten<'a>(items: &[Value<'a>], depth: f64, out: &mut Vec<Value<'a>>) {
    for item in items {
        match item {
            Value::Arr(inner) if depth >= 1.0 && out.len() <= ITEM_LIMIT => {
                flatten(inner, depth - 1.0, out);
            }
            other => out.push(other.clone()),
        }
    }
}

/// `sort` on a copy; stable, as JavaScript's is.
pub(super) fn sorted<'a>(
    run: &mut Run<'a>,
    items: &[Value<'a>],
    args: &[Value<'a>],
) -> Option<Value<'a>> {
    if items.len() > 64 || items.iter().any(|item| matches!(item, Value::Undefined)) {
        return None;
    }
    let mut ordered: Vec<Value<'a>> = Vec::new();
    for item in items {
        let mut at = ordered.len();
        while at > 0 {
            let before = ordered.get(at - 1)?;
            let after = match args.first() {
                None | Some(Value::Undefined) => before.to_text()? > item.to_text()?,
                Some(by) => match run.call(by, vec![before.clone(), item.clone()])? {
                    Value::Num(order) if !order.is_nan() => order > 0.0,
                    _ => return None,
                },
            };
            if !after {
                break;
            }
            at -= 1;
        }
        ordered.insert(at, item.clone());
    }
    Some(Value::array(ordered))
}

pub(super) fn number_method<'a>(number: f64, name: &str, args: &[Value<'a>]) -> Option<Value<'a>> {
    match name {
        "toString" if args.is_empty() => text(Value::Num(number).to_text()?),
        "toFixed" => {
            let digits = if args.is_empty() {
                0.0
            } else {
                number_at(args, 0)?
            };
            if !(0.0..=10.0).contains(&digits) || !number.is_finite() || number.abs() >= 1e12 {
                return None;
            }
            // The two languages break an exact tie differently.
            let scaled = number.abs() * 10f64.powi(digits as i32);
            if (scaled.fract() - 0.5).abs() < 1e-6 {
                return None;
            }
            let shown = format!("{number:.*}", whole(digits));
            // `-0.001.toFixed(1)` is `-0.0` in both, `(-0).toFixed()` is not.
            if number == 0.0 && number.is_sign_negative() {
                return None;
            }
            text(shown)
        }
        _ => None,
    }
}

pub(super) fn builtin_member<'a>(object: &str, name: &str) -> Option<Value<'a>> {
    let path = super::values::builtin(&format!("{object}.{name}"))?;
    Some(match path {
        "Number.MAX_SAFE_INTEGER" => Value::Num(SAFE_INTEGER),
        "Number.MIN_SAFE_INTEGER" => Value::Num(-SAFE_INTEGER),
        "Number.MAX_VALUE" => Value::Num(f64::MAX),
        "Number.EPSILON" => Value::Num(f64::EPSILON),
        "Number.POSITIVE_INFINITY" => Value::Num(f64::INFINITY),
        "Number.NEGATIVE_INFINITY" => Value::Num(f64::NEG_INFINITY),
        "Number.NaN" => Value::Num(f64::NAN),
        _ => Value::Builtin(path),
    })
}

/// `new Name(..)` of a built-in class that runs no code of the project.
pub(super) fn constructed<'a>(name: &str, args: &[Value<'a>]) -> Option<(&'static str, Value<'a>)> {
    let literal = |value: &Value<'a>| !value.has_identity();
    Some(match name {
        "Object" if args.is_empty() => ("Object", Value::Obj(Rc::new(Vec::new()))),
        "Array" => ("Array", array_of_length(args)?),
        "Date" if args.iter().all(literal) => ("Date", Value::Host("Date")),
        "Error" if args.iter().all(literal) => ("Error", Value::Host("Error")),
        "Map" if args.is_empty() => ("Map", Value::Host("Map")),
        "Set" if args.is_empty() => ("Set", Value::Host("Set")),
        "WeakMap" if args.is_empty() => ("WeakMap", Value::Host("WeakMap")),
        "WeakSet" if args.is_empty() => ("WeakSet", Value::Host("WeakSet")),
        _ => return None,
    })
}

/// `Array(..)`: the values given, or that many places without a value.
fn array_of_length<'a>(args: &[Value<'a>]) -> Option<Value<'a>> {
    let [Value::Num(length)] = args else {
        return Some(Value::array(args.to_vec()));
    };
    let valid = length.fract() == 0.0 && (0.0..=ITEM_LIMIT as f64).contains(length);
    valid.then(|| Value::array(vec![Value::Hole; whole(*length)]))
}

/// `Array.from(from, by)` for an array, a text, or `{ length: 3 }`.
fn array_from<'a>(run: &mut Run<'a>, args: &[Value<'a>]) -> Option<Value<'a>> {
    let items: Vec<Value<'a>> = match args.first()? {
        Value::Arr(items) => items.iter().cloned().map(Value::filled).collect(),
        Value::Str(letters) => letters
            .chars()
            .map(|letter| text(letter.to_string()))
            .collect::<Option<_>>()?,
        Value::Obj(members) => {
            let [(name, Value::Num(length))] = members.as_slice() else {
                return None;
            };
            let valid = length.fract() == 0.0 && (0.0..=ITEM_LIMIT as f64).contains(length);
            if name != "length" || !valid {
                return None;
            }
            vec![Value::Undefined; whole(*length)]
        }
        _ => return None,
    };
    let by = match args.get(1) {
        None | Some(Value::Undefined) => return Some(Value::array(items)),
        Some(by) => by.clone(),
    };
    let mut mapped = Vec::new();
    for (at, item) in items.into_iter().enumerate() {
        mapped.push(run.call(&by, vec![item, Value::Num(at as f64)])?);
    }
    Some(Value::array(mapped))
}

/// `JSON.stringify` of plain data.
fn json(value: &Value<'_>, out: &mut String) -> Option<()> {
    if out.len() > ITEM_LIMIT {
        return None;
    }
    match value {
        Value::Str(letters) => {
            out.push('"');
            for letter in letters.chars() {
                match letter {
                    '"' | '\\' => out.extend(['\\', letter]),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    letter if letter.is_ascii_control() && letter != '\u{7f}' => return None,
                    letter => out.push(letter),
                }
            }
            out.push('"');
        }
        Value::Num(number) if !number.is_finite() => out.push_str("null"),
        Value::Null | Value::Bool(_) | Value::Num(_) => out.push_str(&value.to_text()?),
        Value::Arr(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                match item {
                    Value::Undefined | Value::Hole => out.push_str("null"),
                    item => json(item, out)?,
                }
            }
            out.push(']');
        }
        Value::Obj(members) if listed_in_order(members) => {
            out.push('{');
            let mut first = true;
            for (name, value) in members.iter() {
                if name == "toJSON" {
                    return None;
                }
                if matches!(value, Value::Undefined) {
                    continue;
                }
                if !std::mem::take(&mut first) {
                    out.push(',');
                }
                json(&text(name)?, out)?;
                out.push(':');
                json(value, out)?;
            }
            out.push('}');
        }
        _ => return None,
    }
    Some(())
}

/// `value instanceof Class` for a built-in class.
pub(super) fn instance_of(value: &Value<'_>, class: &Value<'_>) -> Option<bool> {
    let Value::Builtin(class) = class else {
        return None;
    };
    // A class, not a method or a namespace.
    if class.contains('.') || !class.starts_with(|first: char| first.is_ascii_uppercase()) {
        return None;
    }
    if !value.has_identity() {
        return Some(false);
    }
    let own = match value {
        Value::Arr(_) => "Array",
        Value::Obj(_) => "Object",
        Value::Regex(_) => "RegExp",
        Value::Func(_) => "Function",
        Value::Promise(_) => "Promise",
        Value::Host(own) => own,
        _ => return None,
    };
    Some(*class == own || *class == "Object")
}

/// A whole number to a whole power, which both languages compute exactly.
pub(super) fn power(base: f64, exponent: f64) -> Option<f64> {
    if base.fract() != 0.0 || exponent.fract() != 0.0 || !(0.0..=53.0).contains(&exponent) {
        return None;
    }
    let mut power = 1.0;
    for _ in 0..whole(exponent) {
        power *= base;
    }
    (power.abs() <= SAFE_INTEGER).then_some(power)
}

/// The class `Object.prototype.toString` names.
fn class_name(value: &Value<'_>) -> Option<&'static str> {
    Some(match value {
        Value::Undefined => "Undefined",
        Value::Null => "Null",
        Value::Bool(_) => "Boolean",
        Value::Num(_) => "Number",
        Value::Str(_) => "String",
        Value::Arr(_) => "Array",
        Value::Obj(_) => "Object",
        Value::Regex(_) => "RegExp",
        Value::Func(function) if !function.is_async => "Function",
        Value::Host(class) => class,
        _ => return None,
    })
}

pub(super) fn call_builtin<'a>(
    run: &mut Run<'a>,
    path: &str,
    args: &[Value<'a>],
) -> Option<Value<'a>> {
    let first = argument(args, 0);
    let number = |by: fn(f64) -> f64| Some(Value::Num(by(first.to_number()?)));
    match path {
        "Math.min" | "Math.max" => {
            let mut best: Option<f64> = None;
            for argument in args {
                let Value::Num(next) = argument else {
                    return None;
                };
                if next.is_nan() || *next == 0.0 && best == Some(0.0) {
                    return None;
                }
                best = Some(match best {
                    Some(best) if (path == "Math.min") == (best < *next) => best,
                    _ => *next,
                });
            }
            best.map(Value::Num)
        }
        "Math.abs" => number(f64::abs),
        "Math.floor" => number(f64::floor),
        "Math.ceil" => number(f64::ceil),
        "Math.trunc" => number(f64::trunc),
        "Math.sign" => number(|value| {
            if value == 0.0 || value.is_nan() {
                value
            } else {
                value.signum()
            }
        }),
        // Halves go up, and what lands on zero from below is `-0`.
        "Math.round" => number(|value| {
            let floor = value.floor();
            if value - floor >= 0.5 {
                if floor.to_bits() == (-1.0f64).to_bits() {
                    -0.0
                } else {
                    floor + 1.0
                }
            } else {
                floor
            }
        }),
        "Math.pow" => {
            let exponent = argument(args, 1).to_number()?;
            power(first.to_number()?, exponent).map(Value::Num)
        }
        "Math.sqrt" => number(f64::sqrt),
        "Number" => Some(Value::Num(if args.is_empty() {
            0.0
        } else {
            first.to_number()?
        })),
        "Number.isInteger" => Some(Value::Bool(
            matches!(first, Value::Num(value) if value.is_finite() && value.fract() == 0.0),
        )),
        "Number.isSafeInteger" => Some(Value::Bool(
            matches!(first, Value::Num(value) if value.fract() == 0.0 && value.abs() <= SAFE_INTEGER),
        )),
        "Number.isFinite" => Some(Value::Bool(
            matches!(first, Value::Num(value) if value.is_finite()),
        )),
        "Number.isNaN" => Some(Value::Bool(
            matches!(first, Value::Num(value) if value.is_nan()),
        )),
        "isNaN" => Some(Value::Bool(first.to_number()?.is_nan())),
        "isFinite" => Some(Value::Bool(first.to_number()?.is_finite())),
        "parseInt" | "Number.parseInt" => {
            let radix = match args.get(1) {
                None | Some(Value::Undefined) => None,
                Some(Value::Num(radix)) if (2.0..=36.0).contains(radix) && radix.fract() == 0.0 => {
                    Some(u32::try_from(whole(*radix)).ok()?)
                }
                Some(_) => return None,
            };
            let shown = first.to_text()?;
            let shown = shown.trim();
            let (sign, digits) = match shown.strip_prefix('-') {
                Some(rest) => (-1.0, rest),
                None => (1.0, shown.strip_prefix('+').unwrap_or(shown)),
            };
            if radix.is_none_or(|radix| radix == 16)
                && (digits.starts_with("0x") || digits.starts_with("0X"))
            {
                return None;
            }
            let radix = radix.unwrap_or(10);
            let end = digits
                .chars()
                .position(|digit| !digit.is_digit(radix))
                .unwrap_or(digits.len());
            let digits = digits.get(..end)?;
            Some(Value::Num(if digits.is_empty() {
                f64::NAN
            } else if radix == 10 {
                sign * digits.parse::<f64>().ok()?
            } else {
                // Exact below 2^53 only.
                let whole = u64::from_str_radix(digits, radix).ok()?;
                if whole > 1 << 53 {
                    return None;
                }
                sign * whole as f64
            }))
        }
        "encodeURI" | "encodeURIComponent" => {
            let plain = if path == "encodeURI" {
                "-_.!~*'();/?:@&=+$,#"
            } else {
                "-_.!~*'()"
            };
            let mut out = String::new();
            for letter in first.to_text()?.chars() {
                if letter.is_ascii_alphanumeric() || plain.contains(letter) {
                    out.push(letter);
                } else {
                    out.push_str(&format!("%{:02X}", u32::from(letter)));
                }
            }
            text(out)
        }
        // Only escapes of ASCII; another one may be malformed and throw.
        "decodeURIComponent" => {
            let shown = first.to_text()?;
            let mut parts = shown.split('%');
            let mut out = parts.next()?.to_string();
            for part in parts {
                let code = u8::from_str_radix(part.get(..2)?, 16).ok()?;
                if part.starts_with('+') || !code.is_ascii() {
                    return None;
                }
                out.push(char::from(code));
                out.push_str(part.get(2..)?);
            }
            text(out)
        }
        "String" => {
            if args.is_empty() {
                text("")
            } else {
                text(first.to_text()?)
            }
        }
        "Boolean" => Some(Value::Bool(first.truthy())),
        "Array.isArray" => Some(Value::Bool(matches!(first, Value::Arr(_)))),
        "Object.keys" | "Object.values" | "Object.entries" => {
            let Value::Obj(members) = &first else {
                return None;
            };
            if !listed_in_order(members) {
                return None;
            }
            let mut listed = Vec::new();
            for (name, value) in members.iter() {
                listed.push(match path {
                    "Object.keys" => text(name)?,
                    "Object.values" => value.clone(),
                    _ => Value::array(vec![text(name)?, value.clone()]),
                });
            }
            Some(Value::array(listed))
        }
        "Symbol.for" => match &first {
            Value::Str(name) => Some(Value::Symbol(name.clone())),
            _ => None,
        },
        "JSON.stringify" if args.len() == 1 && !matches!(first, Value::Undefined) => {
            let mut out = String::new();
            json(&first, &mut out)?;
            text(out)
        }
        "Object.freeze" => Some(first),
        "Object.create" if args.len() == 1 && matches!(first, Value::Null) => {
            Some(Value::Obj(Rc::new(Vec::new())))
        }
        // An object stays itself; a primitive would get a wrapper.
        "Object" if first.has_identity() => Some(first),
        "Object.is" => {
            let second = argument(args, 1);
            Some(Value::Bool(match (&first, &second) {
                (Value::Num(_), Value::Num(_)) => first.same(&second),
                _ => first.strictly_equals(&second)?,
            }))
        }
        // Only onto an object just made; the caller checks that.
        "Object.assign" => {
            let Value::Obj(members) = &first else {
                return None;
            };
            let mut members = members.to_vec();
            for source in args.get(1..)? {
                match source {
                    Value::Obj(more) => {
                        for (name, value) in more.iter() {
                            match members.iter_mut().find(|(known, _)| known == name) {
                                Some(slot) => slot.1 = value.clone(),
                                None => members.push((name.clone(), value.clone())),
                            }
                        }
                    }
                    source if source.has_identity() || matches!(source, Value::Str(_)) => {
                        return None;
                    }
                    _ => {}
                }
            }
            Some(Value::Obj(Rc::new(members)))
        }
        "Array" => array_of_length(args),
        "Array.of" => Some(Value::array(args.to_vec())),
        "Array.from" => array_from(run, args),
        "Object.prototype.toString.call" => text(format!("[object {}]", class_name(&first)?)),
        _ => None,
    }
}
