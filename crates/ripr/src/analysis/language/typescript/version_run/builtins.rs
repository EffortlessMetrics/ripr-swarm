//! The string, array, regular-expression and global functions the version
//! reader knows. Each follows JavaScript on the inputs it accepts and gives
//! `None` for the rest.

use super::budget;
use super::collections::Collection;
use super::interpreter::Run;
use super::json;
use super::values::{
    BARE, Role, SOME_TIME, SYMBOL_KEY, TEXT_LIMIT, Value, builtin, class_of, listed, parent_class,
    prototype_of, text, whole,
};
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
    budget::spend_letters(value.len())?;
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
        // A Turkish host writes an `i` in another way.
        "toLocaleLowerCase" if args.is_empty() && !value.contains('I') => {
            text(value.to_ascii_lowercase())
        }
        "toLocaleUpperCase" if args.is_empty() && !value.contains('i') => {
            text(value.to_ascii_uppercase())
        }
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
                short(&whole)?;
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
            Value::array(parts?)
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
            Value::array(parts?)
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
                    pattern.matches(value, pattern.global)?
                }
                _ => return None,
            };
            let mut whole = String::new();
            let mut from = 0;
            for (start, end) in matches {
                let matched = value.get(start..end)?;
                let groups = match args.first()? {
                    Value::Regex(pattern) if pattern.captures > 0 => {
                        let (_, groups) = pattern.capture(value, start)??;
                        let group = |place: Option<(usize, usize)>| {
                            place.map(|(start, end)| value.get(start..end).unwrap_or_default())
                        };
                        groups.into_iter().map(group).collect()
                    }
                    _ => Vec::new(),
                };
                whole.push_str(value.get(from..start)?);
                match args.get(1)? {
                    Value::Str(template) => whole.push_str(&expanded(template, matched, &groups)?),
                    by @ Value::Func(_) => {
                        let mut given = vec![text(matched)?];
                        for group in &groups {
                            given.push(group.map_or(Some(Value::Undefined), text)?);
                        }
                        given.extend([Value::Num(start as f64), text(value)?]);
                        whole.push_str(&run.call(by, given)?.to_text()?);
                    }
                    _ => return None,
                }
                short(&whole)?;
                from = end;
            }
            whole.push_str(value.get(from..)?);
            text(whole)
        }
        _ => None,
    }
}

/// Whether a text the reader is still building may grow.
fn short(text: &str) -> Option<()> {
    (text.len() <= TEXT_LIMIT).then_some(())
}

/// A replacement text with `$$`, `$&` and `$1` read. The text around the match
/// is not. A number without a group stands for itself.
fn expanded(template: &str, matched: &str, groups: &[Option<&str>]) -> Option<String> {
    let mut out = String::new();
    let mut rest = template;
    while let Some(at) = rest.find('$') {
        out.push_str(rest.get(..at)?);
        let after = rest.get(at + 1..)?;
        let read = match after.as_bytes().first() {
            Some(b'$') => {
                out.push('$');
                1
            }
            Some(b'&') => {
                out.push_str(matched);
                1
            }
            Some(b'`' | b'\'') => return None,
            Some(b'<') if !groups.is_empty() => return None,
            // `$12` is the twelfth group where there is one, else the first
            // and a `2`.
            _ => {
                let group = |digits: usize| {
                    let number = after.get(..digits)?;
                    let plain = number.bytes().all(|byte| byte.is_ascii_digit());
                    let number = plain.then(|| number.parse::<usize>().ok()).flatten()?;
                    Some((
                        digits,
                        groups.get(number.checked_sub(1)?)?.unwrap_or_default(),
                    ))
                };
                match group(2).or_else(|| group(1)) {
                    Some((digits, held)) => {
                        out.push_str(held);
                        digits
                    }
                    None => {
                        out.push('$');
                        0
                    }
                }
            }
        };
        short(&out)?;
        rest = after.get(read..)?;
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
    budget::spend(items.len())?;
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
        "findLast" | "findLastIndex" if one => {
            for (at, item) in items.iter().enumerate().rev() {
                if test(item, at)?.truthy() {
                    return Some(if name == "findLast" {
                        item.clone()
                    } else {
                        Value::Num(at as f64)
                    });
                }
            }
            Some(if name == "findLast" {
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
            Value::array(kept)
        }
        "map" | "flatMap" if one => {
            let mut mapped = Vec::new();
            for (at, item) in items.iter().enumerate() {
                match test(item, at)? {
                    Value::Arr(inner) if name == "flatMap" => flatten(&inner, 0.0, &mut mapped)?,
                    value => mapped.push(value),
                }
                if mapped.len() > ITEM_LIMIT {
                    return None;
                }
            }
            Value::array(mapped)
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
                budget::spend_letters(separator.len())?;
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
            Value::array(items.get(from..to.max(from))?.to_vec())
        }
        // What a new array gives up; nothing reads what stays in it.
        "splice" if one => {
            let from = relative(args, 0, items.len(), 0)?;
            Value::array(items.get(from..)?.to_vec())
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
                if joined.len() > ITEM_LIMIT {
                    return None;
                }
            }
            Value::array(joined)
        }
        "flat" => {
            let depth = if args.is_empty() {
                1.0
            } else {
                number_at(args, 0)?
            };
            let mut out = Vec::new();
            flatten(items, depth, &mut out)?;
            Value::array(out)
        }
        // Only on an array just made; the caller checks that.
        "fill" if one => Value::array(vec![argument(args, 0); items.len()]),
        "toReversed" => Value::array(items.iter().rev().cloned().collect()),
        "toSorted" => sorted(run, items, args),
        _ => None,
    }
}

fn flatten<'a>(items: &[Value<'a>], depth: f64, out: &mut Vec<Value<'a>>) -> Option<()> {
    budget::spend(items.len())?;
    for item in items {
        match item {
            Value::Arr(inner) if depth >= 1.0 => flatten(inner, depth - 1.0, out)?,
            Value::Hole => {}
            other => out.push(other.clone()),
        }
    }
    (out.len() <= ITEM_LIMIT).then_some(())
}

/// `sort` on a copy, step by step as V8 does it for fewer than 64 items: the
/// run the array starts with, then each further item into its place by halves.
/// A comparator that contradicts itself, as `(a, b) => (a > b ? 1 : 0)` does,
/// orders the array by those steps alone.
pub(super) fn sorted<'a>(
    run: &mut Run<'a>,
    items: &[Value<'a>],
    args: &[Value<'a>],
) -> Option<Value<'a>> {
    if items.len() >= 64 || items.iter().any(|item| matches!(item, Value::Undefined)) {
        return None;
    }
    let mut goes_before = |left: &Value<'a>, right: &Value<'a>| {
        Some(match args.first() {
            None | Some(Value::Undefined) => left.to_text()? < right.to_text()?,
            Some(by) => match run.call(by, vec![left.clone(), right.clone()])? {
                Value::Num(order) => order < 0.0,
                Value::Bool(_) => false,
                _ => return None,
            },
        })
    };
    let mut ordered = items.to_vec();
    let [first, second, ..] = items else {
        return Value::array(ordered);
    };
    let descends = goes_before(second, first)?;
    let mut start = 2;
    for pair in items.get(1..)?.windows(2) {
        let [before, item] = pair else { break };
        if goes_before(item, before)? != descends {
            break;
        }
        start += 1;
    }
    if descends {
        ordered.get_mut(..start)?.reverse();
    }
    for (at, item) in items.iter().enumerate().skip(start) {
        let (mut low, mut high) = (0, at);
        while low < high {
            let middle = low + (high - low) / 2;
            if goes_before(item, ordered.get(middle)?)? {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        ordered.get_mut(low..=at)?.rotate_right(1);
    }
    Value::array(ordered)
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
        "toPrecision" if args.len() == 1 => {
            let digits = number_at(args, 0)?;
            if !(1.0..=17.0).contains(&digits) || !number.is_finite() {
                return None;
            }
            text(to_precision(number, whole(digits))?)
        }
        _ => None,
    }
}

/// `number.toPrecision(digits)`.
fn to_precision(number: f64, digits: usize) -> Option<String> {
    const MORE: usize = 25;
    let size = number.abs();
    // The two languages break an exact tie differently.
    let long = format!("{size:.*e}", digits + MORE - 1);
    let written: String = long.split('e').next()?.replace('.', "");
    let rest = written.get(digits..)?.strip_prefix('5');
    if rest.is_some_and(|rest| rest.bytes().all(|byte| byte == b'0')) {
        return None;
    }
    let shown = format!("{size:.*e}", digits - 1);
    let (written, exponent) = shown.split_once('e')?;
    let exponent: i32 = exponent.parse().ok()?;
    let sign = if number < 0.0 { "-" } else { "" };
    let count = i32::try_from(digits).ok()?;
    Some(if exponent < -6 || exponent >= count {
        let plus = if exponent < 0 { "" } else { "+" };
        format!("{sign}{written}e{plus}{exponent}")
    } else {
        let written = written.replace('.', "");
        match usize::try_from(exponent + 1) {
            Ok(before) if before == digits => format!("{sign}{written}"),
            Ok(before) if before > 0 => {
                let (whole, rest) = written.split_at_checked(before)?;
                format!("{sign}{whole}.{rest}")
            }
            _ => {
                let zeros = "0".repeat(usize::try_from(-exponent - 1).ok()?);
                format!("{sign}0.{zeros}{written}")
            }
        }
    })
}

pub(super) fn builtin_member<'a>(object: &str, name: &str) -> Option<Value<'a>> {
    if let (Some(class), "constructor") = (class_of(object), name) {
        return Some(Value::Builtin(class));
    }
    if name == "name" && prototype_of(object).is_some() {
        return text(object);
    }
    let path = builtin(&format!("{object}.{name}"))?;
    Some(match path {
        "Number.MAX_SAFE_INTEGER" => Value::Num(SAFE_INTEGER),
        "Number.MIN_SAFE_INTEGER" => Value::Num(-SAFE_INTEGER),
        "Number.MAX_VALUE" => Value::Num(f64::MAX),
        "Number.EPSILON" => Value::Num(f64::EPSILON),
        "Number.POSITIVE_INFINITY" => Value::Num(f64::INFINITY),
        "Number.NEGATIVE_INFINITY" => Value::Num(f64::NEG_INFINITY),
        "Number.NaN" => Value::Num(f64::NAN),
        "Symbol.iterator" | "Symbol.asyncIterator" | "Symbol.toStringTag" => {
            Value::Symbol(Rc::from(well_known(path)))
        }
        _ => Value::Builtin(path),
    })
}

/// The name a symbol every program shares is held under, which no
/// `Symbol.for` gives.
fn well_known(path: &str) -> String {
    format!("\u{0}{path}")
}

/// An object that says it is of the class `tag`.
pub(super) fn tagged<'a>(tag: &str) -> Option<Value<'a>> {
    let key = format!("{SYMBOL_KEY}{}", well_known("Symbol.toStringTag"));
    Some(Value::Obj(Rc::new(vec![(key, text(tag)?)])))
}

/// Whether `name` asks for the iterator every array or text brings along.
pub(super) fn is_iterator_key(name: &str) -> bool {
    name.strip_prefix(SYMBOL_KEY) == Some(well_known("Symbol.iterator").as_str())
}

/// Whether the object was made without a prototype.
pub(super) fn is_bare(members: &[(String, Value<'_>)]) -> bool {
    members.iter().any(|(name, _)| name == BARE)
}

/// The built-in class whose prototype `value` has.
pub(super) fn own_class(value: &Value<'_>) -> Option<&'static str> {
    Some(match value {
        Value::Arr(_) => "Array",
        Value::Obj(_) | Value::Args(_) => "Object",
        Value::Regex(_) => "RegExp",
        Value::Func(function) if !function.is_async && !function.generator => "Function",
        Value::Promise(_) => "Promise",
        Value::Keyed(collection) => collection.class(),
        Value::Date(_) => "Date",
        Value::Num(_) => "Number",
        Value::Str(_) => "String",
        Value::Bool(_) => "Boolean",
        Value::Host(own) if prototype_of(own).is_some() => own,
        _ => return None,
    })
}

/// `new Date(..)`: a known time, or one the clock gave.
fn date<'a>(args: &[Value<'a>]) -> Option<Value<'a>> {
    Some(match args {
        [] => Value::Host("Date"),
        [Value::Undefined] => Value::Date(f64::NAN),
        [Value::Num(time)] if time.abs() <= 8.64e15 => Value::Date(time.trunc()),
        [Value::Num(_)] => Value::Date(f64::NAN),
        // Most texts follow the rules of the engine.
        [Value::Str(shown)] => Value::Date(written_time(shown)?),
        _ => return None,
    })
}

/// The time `new Date(text)` reads: `2020-01-02`, the same with a `Z` time,
/// and NaN for a text without a digit or the name of a month.
fn written_time(shown: &str) -> Option<f64> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    if !shown.bytes().any(|byte| byte.is_ascii_digit()) {
        let lower = shown.to_ascii_lowercase();
        return (!MONTHS.iter().any(|month| lower.contains(month))).then_some(f64::NAN);
    }
    let number = |range: std::ops::Range<usize>| {
        let digits = shown.get(range)?;
        let plain = digits.bytes().all(|byte| byte.is_ascii_digit());
        plain.then(|| digits.parse::<i64>().ok()).flatten()
    };
    let separated = |at: usize, by: &str| shown.get(at..at + 1) == Some(by);
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    // Every month has 28 days; the rest is left to the engine.
    if !separated(4, "-") || !separated(7, "-") || year < 1970 {
        return None;
    }
    if !(1..=12).contains(&month) || !(1..=28).contains(&day) {
        return None;
    }
    let time = match shown.len() {
        10 => 0,
        20 | 24 if separated(10, "T") && shown.ends_with('Z') => {
            let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
            let milli = match shown.len() {
                24 if separated(19, ".") => number(20..23)?,
                20 => 0,
                _ => return None,
            };
            let valid = hour < 24 && minute < 60 && second < 60;
            if !valid || !separated(13, ":") || !separated(16, ":") {
                return None;
            }
            ((hour * 60 + minute) * 60 + second) * 1_000 + milli
        }
        _ => return None,
    };
    // Days since 1970, counted in years that start in March.
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let days = 365 * year + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day;
    Some(((days - 719_469) * 86_400_000 + time) as f64)
}

/// A method of a `Date` whose time is `time`, `None` when the clock gave it.
pub(super) fn date_method<'a>(
    time: Option<f64>,
    name: &str,
    args: &[Value<'a>],
) -> Option<Value<'a>> {
    if !matches!(name, "valueOf" | "getTime") || !args.is_empty() {
        return None;
    }
    Some(time.map_or(Value::Host(SOME_TIME), Value::Num))
}

/// `new Name(..)` of a built-in class that runs no code of the project.
pub(super) fn constructed<'a>(
    run: &mut Run<'a>,
    name: &str,
    args: &[Value<'a>],
) -> Option<(&'static str, Value<'a>)> {
    let literal = |value: &Value<'a>| !value.has_identity();
    Some(match name {
        "Object" if args.is_empty() => ("Object", Value::Obj(Rc::new(Vec::new()))),
        "Array" => ("Array", array_of_length(args)?),
        "Date" => ("Date", date(args)?),
        "Error" | "TypeError" | "RangeError" | "SyntaxError" if args.iter().all(literal) => {
            let class = builtin(name)?;
            (class, Value::Host(class))
        }
        "Blob" | "File" => {
            let class = builtin(name)?;
            (class, Value::Host(class))
        }
        "Map" | "Set" => {
            let made = Collection::made(name == "Map", args.first(), run)?;
            (made.class(), Value::Keyed(Rc::new(made)))
        }
        // Runs its function at once. One that settles the promise is not
        // followed, so what stands here never settles.
        "Promise" => {
            let settle = || Value::Builtin("a promise settles");
            if run.call(args.first()?, vec![settle(), settle()]).is_none() {
                // A throw in there rejects the promise and goes no further.
                run.thrown = None;
                return None;
            }
            ("Promise", Value::Host("Promise"))
        }
        "WeakMap" if args.is_empty() => ("WeakMap", Value::Host("WeakMap")),
        "WeakSet" if args.is_empty() => ("WeakSet", Value::Host("WeakSet")),
        _ => return None,
    })
}

/// `Array(..)`: the values given, or that many places without a value.
fn array_of_length<'a>(args: &[Value<'a>]) -> Option<Value<'a>> {
    let [Value::Num(length)] = args else {
        return Value::array(args.to_vec());
    };
    let valid = length.fract() == 0.0 && (0.0..=ITEM_LIMIT as f64).contains(length);
    if !valid {
        return None;
    }
    Value::array(vec![Value::Hole; whole(*length)])
}

/// What a built-in reads its first argument through.
fn run_through<'a>(from: &Value<'a>) -> Option<Vec<Value<'a>>> {
    match from {
        // `args` and the caller's copy of its first value hold it, no name.
        Value::Iterated(passing) if Rc::strong_count(passing) <= 2 => passing.current(),
        from => from.iterated(),
    }
}

/// `Array.from(from, by)` for an array, a text, or `{ length: 3 }`.
fn array_from<'a>(run: &mut Run<'a>, args: &[Value<'a>]) -> Option<Value<'a>> {
    // By reference: a clone would look like a second name for an iterator.
    let items = match args.first()? {
        Value::Obj(members) => {
            let held = |name: &str| members.iter().find(|(known, _)| known == name);
            let Some((_, Value::Num(length))) = held("length") else {
                return None;
            };
            let valid = length.fract() == 0.0 && (0.0..=ITEM_LIMIT as f64).contains(length);
            // One with an iterator of its own is not read by its length.
            if !valid || members.iter().any(|(name, _)| name.starts_with(SYMBOL_KEY)) {
                return None;
            }
            (0..whole(*length))
                .map(|at| held(&at.to_string()).map_or(Value::Undefined, |held| held.1.clone()))
                .collect()
        }
        from => run_through(from)?,
    };
    let by = match args.get(1) {
        None | Some(Value::Undefined) => return Value::array(items),
        Some(by) => by.clone(),
    };
    let mut mapped = Vec::new();
    for (at, item) in items.into_iter().enumerate() {
        mapped.push(run.call(&by, vec![item, Value::Num(at as f64)])?);
    }
    Value::array(mapped)
}

/// `value instanceof Class` for a built-in class.
pub(super) fn instance_of(value: &Value<'_>, class: &Value<'_>) -> Option<bool> {
    if let (Value::Class(class, _), true) = (class, value.has_identity()) {
        return match value {
            Value::Instance(instance) => Some(std::ptr::eq(instance.class, *class)),
            Value::Arr(_) | Value::Obj(_) | Value::Keyed(_) => Some(false),
            _ => None,
        };
    }
    if let Value::Class(..) = class {
        return Some(false);
    }
    let Value::Builtin(class) = class else {
        return None;
    };
    // A class, not a method or a namespace.
    if class.contains('.') || !class.starts_with(|first: char| first.is_ascii_uppercase()) {
        return None;
    }
    if !value.has_identity() || matches!(value, Value::Obj(members) if is_bare(members)) {
        return Some(false);
    }
    let mut own = Some(own_class(value)?);
    while let Some(known) = own {
        if known == *class {
            return Some(true);
        }
        own = parent_class(known);
    }
    Some(false)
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
fn class_name(value: &Value<'_>) -> Option<String> {
    let class = match value {
        Value::Undefined => "Undefined",
        Value::Null => "Null",
        Value::Bool(_) => "Boolean",
        Value::Num(_) => "Number",
        Value::Str(_) => "String",
        Value::Arr(_) => "Array",
        Value::Obj(members) => {
            let key = format!("{SYMBOL_KEY}{}", well_known("Symbol.toStringTag"));
            match members.iter().find(|(name, _)| *name == key) {
                Some((_, Value::Str(tag))) => return Some(tag.to_string()),
                Some(_) => return None,
                None => "Object",
            }
        }
        Value::Regex(_) => "RegExp",
        Value::Func(function) if !function.is_async && !function.generator => "Function",
        Value::Keyed(collection) => collection.class(),
        Value::Args(_) => "Arguments",
        Value::Date(_) => "Date",
        Value::Big(_) => "BigInt",
        Value::Symbol(_) => "Symbol",
        Value::Promise(_) => "Promise",
        Value::Host(SOME_TIME) => "Number",
        Value::Host(class) if parent_class(class) == Some("Error") => "Error",
        Value::Host(class) => class,
        // Of these prototypes only some carry a tag of their class.
        Value::Builtin(path) if class_of(path).is_some() => match class_of(path)? {
            "Date" | "RegExp" => "Object",
            class if class == "Error" || parent_class(class) == Some("Error") => "Object",
            class => class,
        },
        Value::Builtin(_) if value.kind() == "function" => "Function",
        _ => return None,
    };
    Some(class.to_string())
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
                if next.is_nan() {
                    return Some(Value::Num(f64::NAN));
                }
                best = Some(match best {
                    // `total_cmp` puts `-0` below `0`, as these two do.
                    Some(best) if (path == "Math.min") == best.total_cmp(next).is_lt() => best,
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
            first.converted_number()?
        })),
        // A clock gives a whole number.
        "Number.isInteger" | "Number.isSafeInteger" | "Number.isFinite" | "isFinite"
            if matches!(first, Value::Host(SOME_TIME)) =>
        {
            Some(Value::Bool(true))
        }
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
        "isNaN" if matches!(first, Value::Host(SOME_TIME)) => Some(Value::Bool(false)),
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
            let hex = digits
                .strip_prefix("0x")
                .or_else(|| digits.strip_prefix("0X"))
                .filter(|_| radix.is_none_or(|radix| radix == 16));
            let radix = radix.unwrap_or(if hex.is_some() { 16 } else { 10 });
            let digits = hex.unwrap_or(digits);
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
        "parseFloat" | "Number.parseFloat" => {
            Some(Value::Num(leading_number(first.to_text()?.trim())))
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
        // A fraction, a missing value or most texts throw.
        "BigInt" => match &first {
            Value::Num(number) if number.fract() == 0.0 && number.abs() <= SAFE_INTEGER => {
                format!("{number:.0}").parse().ok().map(Value::Big)
            }
            Value::Str(digits) if digits.bytes().all(|byte| byte.is_ascii_digit()) => {
                digits.parse().ok().map(Value::Big)
            }
            Value::Big(_) => Some(first),
            _ => None,
        },
        "Array.isArray" => Some(Value::Bool(matches!(first, Value::Arr(_)))),
        "Object.keys" | "Object.values" | "Object.entries" => {
            let places: Vec<(String, Value<'a>)>;
            let members = match &first {
                Value::Obj(members) => listed(members),
                Value::Arr(items) | Value::Args(items) => {
                    if items.iter().any(|item| matches!(item, Value::Hole)) {
                        return None;
                    }
                    let named = |(at, item): (usize, &Value<'a>)| (at.to_string(), item.clone());
                    places = items.iter().enumerate().map(named).collect();
                    places.iter().collect()
                }
                Value::Bool(_) | Value::Num(_) => Vec::new(),
                _ => return None,
            };
            let mut parts = Vec::new();
            for (name, value) in members {
                parts.push(match path {
                    "Object.keys" => text(name)?,
                    "Object.values" => value.clone(),
                    _ => Value::array(vec![text(name)?, value.clone()])?,
                });
            }
            Value::array(parts)
        }
        "Symbol" => run.new_symbol(&first),
        "Symbol.for" => match &first {
            Value::Str(name) => Some(Value::Symbol(name.clone())),
            _ => None,
        },
        "JSON.stringify"
            if !matches!(first, Value::Undefined)
                && matches!(args.get(1), None | Some(Value::Undefined | Value::Null))
                && args.len() <= 3 =>
        {
            text(json::stringified(&first, &json::indent(args.get(2))?)?)
        }
        "JSON.parse" if args.len() == 1 => match &first {
            Value::Str(shown) => json::parsed(shown),
            _ => None,
        },
        "Object.fromEntries" if args.len() == 1 => {
            let mut members: Vec<(String, Value<'a>)> = Vec::new();
            for entry in run_through(args.first()?)? {
                let Value::Arr(pair) = &entry else {
                    return None;
                };
                let part = |at: usize| pair.get(at).cloned().unwrap_or(Value::Undefined).filled();
                let name = part(0).to_key()?;
                if name == "__proto__" {
                    return None;
                }
                budget::spend_names(members.len())?;
                match members.iter_mut().find(|(known, _)| *known == name) {
                    Some(slot) => slot.1 = part(1),
                    None => members.push((name, part(1))),
                }
            }
            Value::object(members)
        }
        "Object.freeze" => Some(first),
        "Object.create" if args.len() == 1 && matches!(first, Value::Null) => {
            let bare = (BARE.to_string(), Value::Null);
            Some(Value::Obj(Rc::new(vec![bare])))
        }
        "Buffer.isBuffer" | "globalThis.Buffer.isBuffer" if !matches!(first, Value::Host(_)) => {
            Some(Value::Bool(false))
        }
        "Array.prototype.slice.call" => match &first {
            Value::Arr(items) | Value::Args(items) => {
                let from = relative(args, 1, items.len(), 0)?;
                let to = relative(args, 2, items.len(), items.len())?;
                Value::array(items.get(from..to.max(from))?.to_vec())
            }
            _ => None,
        },
        // Every other object the reader holds is a plain one.
        "Object.getPrototypeOf" => Some(match &first {
            Value::Obj(members) if is_bare(members) => Value::Null,
            Value::Builtin("Object.prototype") => Value::Null,
            Value::Builtin(path) => Value::Builtin(prototype_of(parent_class(class_of(path)?)?)?),
            value => Value::Builtin(prototype_of(own_class(value)?)?),
        }),
        "Object.hasOwn" | "Object.prototype.hasOwnProperty.call" => {
            let name = argument(args, 1).to_key()?;
            let members = match &first {
                Value::Obj(members) => members,
                Value::Builtin(class) if name == "prototype" && prototype_of(class).is_some() => {
                    return Some(Value::Bool(true));
                }
                Value::Func(function) if name == "prototype" => {
                    return Some(Value::Bool(
                        function.role != Role::Arrow && !function.is_async,
                    ));
                }
                _ => return None,
            };
            Some(Value::Bool(members.iter().any(|(known, _)| *known == name)))
        }
        "Object.getOwnPropertySymbols" => {
            let Value::Obj(members) = &first else {
                return None;
            };
            let symbols = members.iter().filter_map(|(name, _)| {
                let name = name.strip_prefix(SYMBOL_KEY).filter(|_| name != BARE)?;
                Some(Value::Symbol(Rc::from(name)))
            });
            Value::array(symbols.collect())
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
        // Only onto an object just made: `args` and `first` hold it, no name.
        "Object.assign" => {
            let Value::Obj(members) = &first else {
                return None;
            };
            if Rc::strong_count(members) > 2 {
                return None;
            }
            let mut members = members.to_vec();
            for source in args.get(1..)? {
                match source {
                    Value::Obj(more) => {
                        for (name, value) in more.iter().filter(|(name, _)| name != BARE) {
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
            Value::object(members)
        }
        "Promise.resolve" => Some(match first {
            Value::Promise(_) => first,
            value => Value::Promise(Rc::new(value)),
        }),
        "Array" => array_of_length(args),
        "Array.of" => Value::array(args.to_vec()),
        "Array.from" => array_from(run, args),
        "Object.prototype.toString.call" => text(format!("[object {}]", class_name(&first)?)),
        _ => None,
    }
}

/// What `parseFloat` reads at the start of `shown`: the longest decimal number,
/// `NaN` without one.
fn leading_number(shown: &str) -> f64 {
    let digits = |from: usize| {
        let rest = shown.as_bytes().get(from..).unwrap_or_default();
        from + rest.iter().take_while(|byte| byte.is_ascii_digit()).count()
    };
    let signed = |from: usize| from + usize::from(shown[from..].starts_with(['+', '-']));
    let start = signed(0);
    if shown[start..].starts_with("Infinity") {
        return if shown.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let whole = digits(start);
    let mut end = whole;
    if shown[whole..].starts_with('.') {
        let fraction = digits(whole + 1);
        if whole > start || fraction > whole + 1 {
            end = fraction;
        }
    }
    if end > start && shown[end..].starts_with(['e', 'E']) {
        let exponent = signed(end + 1);
        let last = digits(exponent);
        if last > exponent {
            end = last;
        }
    }
    shown[..end].parse().unwrap_or(f64::NAN)
}
