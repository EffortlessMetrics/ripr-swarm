//! Numbers and texts in the formats an f-string names.

use super::{Number, Value};

/// More digits than this are not read.
const MAX_DIGITS: usize = 40;

/// `format(value, spec)` for `[[fill]align][0][width][,][.digits][d|f|g]` on a
/// number and `[[fill]align][width][s]` on a text.
pub(super) fn formatted(value: &Value, spec: &str) -> Option<String> {
    if let Some((fill, align, rest)) = alignment(spec) {
        // `>03d` fills with zeros all the same.
        if rest.starts_with('0') || !fill.is_ascii() {
            return None;
        }
        let (width, rest) = digits(rest)?;
        let text = match value {
            Value::Str(text) if matches!(rest, "" | "s") => text.clone(),
            Value::Str(_) => return None,
            value => formatted(value, rest)?,
        };
        let missing = width.unwrap_or(0).saturating_sub(text.len());
        let before = match align {
            '<' => 0,
            '>' => missing,
            _ => missing / 2,
        };
        let filled = |times: usize| fill.to_string().repeat(times);
        return Some(format!(
            "{}{text}{}",
            filled(before),
            filled(missing - before)
        ));
    }
    if let Value::Str(text) = value {
        let (width, "" | "s") = digits(spec)? else {
            return None;
        };
        if spec.starts_with('0') {
            return None;
        }
        return Some(format!("{text:<0$}", width.unwrap_or(0)));
    }
    let number = match value {
        Value::Int(_) | Value::Float(_) => value.number()?,
        _ => return None,
    };
    let (zeros, rest) = match spec.strip_prefix('0') {
        Some(rest) => (true, rest),
        None => (false, spec),
    };
    let (width, rest) = digits(rest)?;
    let (commas, rest) = match rest.strip_prefix(',') {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let (places, kind) = match rest.strip_prefix('.') {
        Some(rest) => {
            let (places, kind) = digits(rest)?;
            (Some(places?), kind)
        }
        None => (None, rest),
    };
    let text = match (number, kind, places) {
        (Number::Int(value), "" | "d", None) => value.to_string(),
        (number, "f", places) => fixed(number.float()?, places.unwrap_or(6))?,
        (number, "g", places) if !commas => general(number.float()?, places.unwrap_or(6).max(1))?,
        _ => return None,
    };
    let (sign, text) = match text.strip_prefix('-') {
        Some(text) => ("-", text),
        None => ("", text.as_str()),
    };
    let text = if commas {
        grouped(text)
    } else {
        text.to_string()
    };
    let missing = width.unwrap_or(0).saturating_sub(sign.len() + text.len());
    match (zeros, commas) {
        // Python groups the zeros it adds.
        (true, true) if missing > 0 => None,
        (true, _) => Some(format!("{sign}{}{text}", "0".repeat(missing))),
        (false, _) => Some(format!("{}{sign}{text}", " ".repeat(missing))),
    }
}

/// The fill, the `<`, `>` or `^` and the rest of a format that starts with them.
fn alignment(spec: &str) -> Option<(char, char, &str)> {
    let mut letters = spec.chars();
    let (first, second) = (letters.next()?, letters.next());
    let aligns = |letter: &char| matches!(letter, '<' | '>' | '^');
    match second.filter(aligns) {
        Some(align) => Some((first, align, letters.as_str())),
        None if aligns(&first) => Some((' ', first, spec.get(1..)?)),
        None => None,
    }
}

/// The number `text` starts with, and what follows it.
fn digits(text: &str) -> Option<(Option<usize>, &str)> {
    let end = text
        .find(|letter: char| !letter.is_ascii_digit())
        .unwrap_or(text.len());
    let (number, rest) = text.split_at_checked(end)?;
    if number.is_empty() {
        return Some((None, rest));
    }
    let number = number.parse().ok()?;
    (number <= MAX_DIGITS).then_some((Some(number), rest))
}

/// `value` with `places` digits after the point. A value halfway between two
/// results is not read.
pub(super) fn fixed(value: f64, places: usize) -> Option<String> {
    if !value.is_finite() || value.abs() >= 1e15 || places > MAX_DIGITS {
        return None;
    }
    let exact = format!("{value:.*}", places + 60);
    let dropped = exact.get(exact.len().checked_sub(60)?..)?;
    (!halfway(dropped)).then(|| format!("{value:.places$}"))
}

fn halfway(dropped: &str) -> bool {
    dropped
        .strip_prefix('5')
        .is_some_and(|rest| rest.bytes().all(|digit| digit == b'0'))
}

/// `value` with `places` significant digits and no trailing zeros, where
/// Python writes no exponent.
fn general(value: f64, places: usize) -> Option<String> {
    if value == 0.0 {
        return None;
    }
    let rounded = format!("{value:.*e}", places.checked_sub(1)?);
    let exponent: i32 = rounded.split_once('e')?.1.parse().ok()?;
    let after = i32::try_from(places)
        .ok()?
        .checked_sub(1)?
        .checked_sub(exponent)?;
    if exponent < -4 || after < 0 {
        return None;
    }
    let text = fixed(value, usize::try_from(after).ok()?)?;
    Some(if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    })
}

/// `1234567.5` as `1,234,567.5`.
fn grouped(text: &str) -> String {
    let (whole, rest) = match text.split_once('.') {
        Some((whole, rest)) => (whole, Some(rest)),
        None => (text, None),
    };
    let mut grouped = String::new();
    for (at, digit) in whole.chars().enumerate() {
        if at > 0 && (whole.len() - at).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    if let Some(rest) = rest {
        grouped.push('.');
        grouped.push_str(rest);
    }
    grouped
}
