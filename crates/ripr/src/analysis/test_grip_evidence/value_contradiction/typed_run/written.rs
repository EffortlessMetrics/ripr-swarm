//! `format!` (#21786). The text comes from the standard library's own
//! formatting of the value.

use super::texts::MAX_TEXT;
use super::values::Data;

/// The widest place that is read.
const MAX_WIDTH: usize = 64;

/// A part of what `format!` writes: a text, or an operand by its position.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Part {
    Text(String),
    Operand(usize, Style),
}

/// How an operand is written: `{}`, `{:?}`, `{:>4}`, `{:04}`, `{:.2}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Style {
    debug: bool,
    side: Option<char>,
    zeros: bool,
    width: usize,
    digits: Option<usize>,
}

/// The parts of a format text with `given` operands, and the names it reads
/// from around it, which take the positions after those. `None` for a style
/// that is not read, or an operand that is missing.
pub(super) fn parts(format: &str, given: usize) -> Option<(Vec<Part>, Vec<String>)> {
    let mut parts = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut text = String::new();
    let mut next = 0;
    let mut rest = format;
    while let Some(at) = rest.find(['{', '}']) {
        let (before, brace) = rest.split_at(at);
        text.push_str(before);
        if let Some(after) = ["{{", "}}"].iter().find_map(|two| brace.strip_prefix(two)) {
            text.push_str(&brace[..1]);
            rest = after;
            continue;
        }
        let (inside, after) = brace.strip_prefix('{')?.split_once('}')?;
        rest = after;
        let (operand, style) = inside.split_once(':').unwrap_or((inside, ""));
        let operand = operand.trim();
        let position = if operand.is_empty() {
            next += 1;
            next - 1
        } else if operand.starts_with(|c: char| c.is_ascii_digit()) {
            operand.parse().ok().filter(|at| *at < given)?
        } else {
            let known = names.iter().position(|name| name == operand);
            given
                + known.unwrap_or_else(|| {
                    names.push(operand.to_string());
                    names.len() - 1
                })
        };
        if operand.is_empty() && position >= given {
            return None;
        }
        parts.push(Part::Text(std::mem::take(&mut text)));
        parts.push(Part::Operand(position, style_of(style.trim_end())?));
    }
    text.push_str(rest);
    parts.push(Part::Text(text));
    Some((parts, names))
}

fn style_of(text: &str) -> Option<Style> {
    let mut style = Style::default();
    let mut rest = text;
    // `{:+4}` writes the sign, though `+4` parses as a width.
    if text.contains('+') {
        return None;
    }
    if let Some(shown) = rest.strip_suffix('?') {
        style.debug = true;
        rest = shown;
    }
    if let Some(side) = rest.chars().next().filter(|side| "<>^".contains(*side)) {
        style.side = Some(side);
        rest = &rest[1..];
    }
    if let Some(digits) = rest.strip_prefix('0').filter(|digits| !digits.is_empty()) {
        style.zeros = true;
        rest = digits;
    }
    let (width, digits) = match rest.split_once('.') {
        Some((width, digits)) => (width, Some(digits.parse().ok()?)),
        None => (rest, None),
    };
    style.digits = digits;
    if !width.is_empty() {
        style.width = width.parse().ok()?;
    }
    let read = style.width <= MAX_WIDTH && digits.unwrap_or(0) <= MAX_WIDTH;
    // `{:?}` with a width or a precision is not read.
    (read
        && !(style.debug
            && style
                != Style {
                    debug: true,
                    ..Style::default()
                }))
    .then_some(style)
}

/// The whole text.
pub(super) fn text(parts: &[Part], operands: &[Data]) -> Option<Data> {
    let mut whole = String::new();
    for part in parts {
        match part {
            Part::Text(text) => whole.push_str(text),
            Part::Operand(at, style) => whole.push_str(&written(operands.get(*at)?, *style)?),
        }
        if whole.len() > MAX_TEXT {
            return None;
        }
    }
    Some(Data::Text(whole))
}

fn written(value: &Data, style: Style) -> Option<String> {
    let Style { width, digits, .. } = style;
    if style.debug {
        return match value {
            Data::Int(value, _) => Some(format!("{value:?}")),
            Data::Bool(value) => Some(format!("{value:?}")),
            Data::Char(value) => Some(format!("{value:?}")),
            Data::Text(value) => Some(format!("{value:?}")),
            _ => None,
        };
    }
    // Only a number is filled with zeros, and a precision cuts a text.
    let plain = match value {
        Data::Int(value, _) if digits.is_none() => {
            if style.zeros {
                return Some(format!("{value:0width$}"));
            }
            value.to_string()
        }
        Data::Text(value) if !style.zeros => match digits {
            Some(digits) => value.chars().take(digits).collect(),
            None => value.clone(),
        },
        Data::Char(value) if !style.zeros && digits.is_none() => value.to_string(),
        Data::Bool(value) if !style.zeros && digits.is_none() => value.to_string(),
        _ => return None,
    };
    let number = matches!(value, Data::Int(..));
    Some(match style.side {
        Some('^') => format!("{plain:^width$}"),
        Some('>') => format!("{plain:>width$}"),
        None if number => format!("{plain:>width$}"),
        _ => format!("{plain:<width$}"),
    })
}
