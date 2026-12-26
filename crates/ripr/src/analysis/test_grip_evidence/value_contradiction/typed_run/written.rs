//! `format!` (#21786, #21789). The text comes from the standard library's own
//! formatting of the value.

use super::decimals::FloatType;
use super::texts::MAX_TEXT;
use super::values::{Data, IntType};

/// The widest place, and the longest fraction, that is read.
const MAX_WIDTH: usize = 64;

/// A part of what `format!` writes: a text, or an operand by its position.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Part {
    Text(String),
    Operand(usize, Style),
}

/// How an operand is written: `{}`, `{:?}`, `{:*>4}`, `{:+04}`, `{:.2}`,
/// `{:#x}`, `{:w$.p$}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Style {
    kind: Kind,
    fill: char,
    side: Option<char>,
    plus: bool,
    prefix: bool,
    zeros: bool,
    width: Option<Size>,
    digits: Option<Size>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Display,
    Debug,
    /// `x`, `X`, `o` or `b`.
    Digits(char),
}

/// A number the format spells, or the operand that holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Size {
    Fixed(usize),
    Operand(usize),
}

/// The operands of a format: how many are given by position, and the names
/// that are read, which take the positions after those.
struct Operands {
    given: usize,
    names: Vec<String>,
}

impl Operands {
    /// The operand that `0` or `name` stands for.
    fn position(&mut self, operand: &str) -> Option<usize> {
        if operand.starts_with(|c: char| c.is_ascii_digit()) {
            return operand.parse().ok().filter(|at| *at < self.given);
        }
        let known = self.names.iter().position(|name| name == operand);
        let at = known.unwrap_or_else(|| {
            self.names.push(operand.to_string());
            self.names.len() - 1
        });
        Some(self.given + at)
    }

    /// `4`, `0$` or `width$`.
    fn size(&mut self, text: &str) -> Option<Size> {
        if let Some(operand) = text.strip_suffix('$') {
            return (!operand.is_empty()).then(|| self.position(operand).map(Size::Operand))?;
        }
        let digits = text.bytes().all(|byte| byte.is_ascii_digit());
        digits.then(|| text.parse().ok().map(Size::Fixed))?
    }

    fn style(&mut self, text: &str) -> Option<Style> {
        let mut rest = text;
        let mut starts = rest.chars();
        let is_side = |side: &char| "<>^".contains(*side);
        let (first, second) = (starts.next(), starts.next().filter(is_side));
        let (fill, side) = match (first, second) {
            (Some(fill), Some(side)) => (fill, Some(side)),
            _ => (' ', first.filter(is_side)),
        };
        if side.is_some() {
            let taken = if second.is_some() { fill.len_utf8() } else { 0 };
            rest = &text[taken + 1..];
        }
        let plus = take(&mut rest, '+');
        let prefix = take(&mut rest, '#');
        let zeros = !rest.starts_with("0$") && take(&mut rest, '0');
        let kind = match rest.chars().next_back() {
            Some('?') => Kind::Debug,
            Some(digits @ ('x' | 'X' | 'o' | 'b')) => Kind::Digits(digits),
            _ => Kind::Display,
        };
        if kind != Kind::Display {
            rest = &rest[..rest.len() - 1];
        }
        let (width, digits) = match rest.split_once('.') {
            Some((width, digits)) => (width, Some(self.size(digits)?)),
            None => (rest, None),
        };
        let width = if width.is_empty() {
            None
        } else {
            Some(self.size(width)?)
        };
        Some(Style {
            kind,
            fill,
            side,
            plus,
            prefix,
            zeros,
            width,
            digits,
        })
    }
}

/// Takes `sign` off the front of `text`, and tells whether it stood there.
fn take(text: &mut &str, sign: char) -> bool {
    let after = text.strip_prefix(sign);
    if let Some(after) = after {
        *text = after;
    }
    after.is_some()
}

/// The parts of a format text with `given` operands, and the names it reads,
/// which take the positions after those. `None` for a style that is not read,
/// or an operand that is missing.
pub(super) fn parts(format: &str, given: usize) -> Option<(Vec<Part>, Vec<String>)> {
    let mut operands = Operands {
        given,
        names: Vec::new(),
    };
    let mut parts = Vec::new();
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
            (next <= given).then_some(next - 1)?
        } else {
            operands.position(operand)?
        };
        parts.push(Part::Text(std::mem::take(&mut text)));
        parts.push(Part::Operand(position, operands.style(style.trim_end())?));
    }
    text.push_str(rest);
    parts.push(Part::Text(text));
    Some((parts, operands.names))
}

/// The whole text.
pub(super) fn text(parts: &[Part], operands: &[Data]) -> Option<Data> {
    let mut whole = String::new();
    for part in parts {
        match part {
            Part::Text(text) => whole.push_str(text),
            Part::Operand(at, style) => {
                whole.push_str(&written(operands.get(*at)?, *style, operands)?);
            }
        }
        if whole.len() > MAX_TEXT {
            return None;
        }
    }
    Some(Data::Text(whole))
}

fn written(value: &Data, style: Style, operands: &[Data]) -> Option<String> {
    let size = |size: Option<Size>| {
        let found = match size {
            None => return Some(None),
            Some(Size::Fixed(size)) => size,
            Some(Size::Operand(at)) => match operands.get(at)? {
                Data::Int(size, _) => usize::try_from(*size).ok()?,
                _ => return None,
            },
        };
        (found <= MAX_WIDTH).then_some(Some(found))
    };
    let (width, digits) = (size(style.width)?, size(style.digits)?);
    let plain = match style.kind {
        Kind::Debug => {
            // These reach into the parts of the value.
            if style.plus || style.prefix || style.zeros || width.is_some() {
                return None;
            }
            return shown(value, digits);
        }
        Kind::Digits(kind) => in_base(value, kind, style.prefix)?,
        // `#` changes no plain text.
        Kind::Display => displayed(value, digits)?,
    };
    let number = matches!(value, Data::Int(..) | Data::Float(..));
    let finite = !matches!(value, Data::Float(value, _) if !value.is_finite());
    if (style.plus || style.zeros) && !(number && finite) {
        return None;
    }
    let plain = if style.plus && !plain.starts_with('-') {
        format!("+{plain}")
    } else {
        plain
    };
    let missing = width.unwrap_or(0).saturating_sub(plain.chars().count());
    if style.zeros {
        // Zeros stand after the sign and the prefix of a base.
        let sign = usize::from(plain.starts_with(['+', '-']));
        let base = matches!(style.kind, Kind::Digits(_)) && style.prefix;
        let at = sign + if base { 2 } else { 0 };
        let (front, rest) = plain.split_at_checked(at)?;
        return Some(format!("{front}{}{rest}", "0".repeat(missing)));
    }
    let left = match style.side {
        Some('<') => 0,
        Some('^') => missing / 2,
        Some(_) => missing,
        None if number => missing,
        None => 0,
    };
    let fill = |count: usize| style.fill.to_string().repeat(count);
    Some(format!("{}{plain}{}", fill(left), fill(missing - left)))
}

/// `{}` and `{:.2}`.
fn displayed(value: &Data, digits: Option<usize>) -> Option<String> {
    Some(match (value, digits) {
        (Data::Int(value, _), None) => value.to_string(),
        (Data::Bool(value), None) => value.to_string(),
        (Data::Char(value), None) => value.to_string(),
        (Data::Text(value), None) => value.clone(),
        (Data::Text(value), Some(digits)) => value.chars().take(digits).collect(),
        (Data::Float(value, Some(ty)), digits) => match (ty, digits) {
            (FloatType::Single, None) => (*value as f32).to_string(),
            (FloatType::Double, None) => value.to_string(),
            (FloatType::Single, Some(digits)) => format!("{:.digits$}", *value as f32),
            (FloatType::Double, Some(digits)) => format!("{value:.digits$}"),
        },
        _ => return None,
    })
}

/// `{:x}`, `{:X}`, `{:o}` and `{:b}`. A number below zero is written as the
/// bits of its type.
fn in_base(value: &Data, kind: char, prefix: bool) -> Option<String> {
    let Data::Int(value, ty) = value else {
        return None;
    };
    let held = if *value < 0 {
        let ty = ty.filter(|ty| !IntType::pointer_sized(*ty))?;
        value.checked_add(1i128.checked_shl(ty.bits())?)?
    } else {
        *value
    };
    Some(match (kind, prefix) {
        ('x', false) => format!("{held:x}"),
        ('x', true) => format!("{held:#x}"),
        ('X', false) => format!("{held:X}"),
        ('X', true) => format!("{held:#X}"),
        ('o', false) => format!("{held:o}"),
        ('o', true) => format!("{held:#o}"),
        ('b', false) => format!("{held:b}"),
        ('b', true) => format!("{held:#b}"),
        _ => return None,
    })
}

/// `{:?}`, and `{:.2?}` for the numbers in it. A type of the project may show
/// itself in any way.
fn shown(value: &Data, digits: Option<usize>) -> Option<String> {
    let all = |parts: &[Data]| {
        let parts = parts.iter().map(|part| shown(part, digits));
        Some(parts.collect::<Option<Vec<_>>>()?.join(", "))
    };
    Some(match (value, digits) {
        (Data::Float(value, Some(ty)), digits) => match (ty, digits) {
            (FloatType::Single, None) => format!("{:?}", *value as f32),
            (FloatType::Double, None) => format!("{value:?}"),
            (_, Some(_)) => displayed(&Data::Float(*value, Some(*ty)), digits)?,
        },
        (Data::Duration(value), None) => format!("{value:?}"),
        (Data::Duration(value), Some(digits)) => format!("{value:.digits$?}"),
        (Data::Variant(name, None), _) => (*name).to_string(),
        (Data::Variant(name, Some(held)), _) => format!("{name}({})", shown(held, digits)?),
        (Data::Tuple(parts), _) if parts.len() == 1 => format!("({},)", all(parts)?),
        (Data::Tuple(parts), _) => format!("({})", all(parts)?),
        (Data::Array(parts), _) => format!("[{}]", all(parts)?),
        (Data::Unit, _) => "()".to_string(),
        // `Debug` of a text reads no precision.
        (Data::Int(value, _), None) => format!("{value:?}"),
        (Data::Bool(value), None) => format!("{value:?}"),
        (Data::Char(value), None) => format!("{value:?}"),
        (Data::Text(value), None) => format!("{value:?}"),
        _ => return None,
    })
}
