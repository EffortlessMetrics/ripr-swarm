//! #21014, #21438, #21789: what `format!` prints for the values the evaluation holds.

use super::Operand;
use super::body_owner::bracketed;
use super::exact_range;
use super::{parse_operand, plain_name};
use ra_ap_syntax::ast;

/// The text of `format!("v{} {name:03}", n + 2)`. A placeholder that [`Spec`]
/// does not hold leaves the text unread.
pub(super) fn formatted(
    tokens: &str,
    eval: &dyn Fn(Option<ast::Expr>) -> Option<Operand>,
) -> Option<Operand> {
    let ast::Expr::ArrayExpr(array) = parse_operand(&bracketed(tokens)?)? else {
        return None;
    };
    let ast::ArrayExprKind::ElementList(mut arguments) = array.kind() else {
        return None;
    };
    let Some(ast::Expr::Literal(template)) = arguments.next() else {
        return None;
    };
    let ast::LiteralKind::String(template) = template.kind() else {
        return None;
    };
    let template = template.value().ok()?.into_owned();
    let mut given = Arguments {
        placed: Vec::new(),
        named: Vec::new(),
        next: 0,
        eval,
    };
    for argument in arguments {
        match &argument {
            // `v = a * 2`
            ast::Expr::BinExpr(named)
                if matches!(
                    named.op_kind(),
                    Some(ast::BinaryOp::Assignment { op: None })
                ) =>
            {
                given
                    .named
                    .push((plain_name(&named.lhs()?)?, eval(named.rhs())?));
            }
            _ => given.placed.push(eval(Some(argument))?),
        }
    }
    let mut text = String::new();
    let mut rest = template.as_str();
    while let Some(at) = rest.find(['{', '}']) {
        text.push_str(rest.get(..at)?);
        rest = rest.get(at..)?;
        if let Some(after) = rest.strip_prefix("{{") {
            text.push('{');
            rest = after;
        } else if let Some(after) = rest.strip_prefix("}}") {
            text.push('}');
            rest = after;
        } else {
            let (name, after) = rest.strip_prefix('{')?.split_once('}')?;
            let (name, spec) = name.split_once(':').unwrap_or((name, ""));
            let value = given.named(name.trim())?;
            text.push_str(&Spec::read(spec, &given)?.print(&value)?);
            rest = after;
        }
    }
    text.push_str(rest);
    Some(Operand::Text(text))
}

/// The values a template prints.
struct Arguments<'a> {
    placed: Vec<Operand>,
    named: Vec<(String, Operand)>,
    next: usize,
    eval: &'a dyn Fn(Option<ast::Expr>) -> Option<Operand>,
}

impl Arguments<'_> {
    /// The value of `{}`, `{1}` or `{name}`.
    fn named(&mut self, name: &str) -> Option<Operand> {
        if name.is_empty() {
            let at = self.next;
            self.next += 1;
            return self.placed.get(at).cloned();
        }
        self.known(name)
    }

    fn known(&self, name: &str) -> Option<Operand> {
        if let Ok(at) = name.parse::<usize>() {
            return self.placed.get(at).cloned();
        }
        if let Some((_, value)) = self.named.iter().find(|(known, _)| known == name) {
            return Some(value.clone());
        }
        (self.eval)(parse_operand(name).filter(|name| plain_name(name).is_some()))
    }

    /// `5`, or the argument of `width$` and `1$`.
    fn size(&self, size: &str) -> Option<usize> {
        let Some(name) = size.strip_suffix('$') else {
            return number(size);
        };
        match self.known(name)? {
            Operand::Int { value, .. } => usize::try_from(value)
                .ok()
                .filter(|size| *size <= MAX_WIDTH),
            _ => None,
        }
    }
}

/// What `{}` prints for a value.
fn displayed(value: &Operand) -> Option<String> {
    match value {
        Operand::Int { value, .. } => Some(value.to_string()),
        Operand::Bool(value) => Some(value.to_string()),
        Operand::Float(value) => value.display(),
        Operand::Text(text) => Some(text.clone()),
        _ => None,
    }
}

/// What `{:?}` prints for a value.
fn debugged(value: &Operand) -> Option<String> {
    Some(match value {
        Operand::Int { value, .. } => value.to_string(),
        Operand::Bool(value) => value.to_string(),
        Operand::Float(value) => value.debug()?,
        // A text of one letter may be a `char`, which has other quotes.
        Operand::Text(text) if text.is_ascii() && text.len() != 1 => format!("{text:?}"),
        Operand::Maybe(None) | Operand::Empty(_) => String::from("None"),
        Operand::Maybe(Some(held)) => format!("Some({})", debugged(held)?),
        Operand::Outcome(Ok(held)) => format!("Ok({})", debugged(held)?),
        Operand::Outcome(Err(held)) => format!("Err({})", debugged(held)?),
        Operand::Vector(values) => {
            let parts: Vec<String> = values.iter().map(debugged).collect::<Option<_>>()?;
            format!("[{}]", parts.join(", "))
        }
        _ => return None,
    })
}

/// What stands after the `:` of a placeholder: `03`, `>5`, `*^9`, `.2`, `+`,
/// `#x`, `w$` or `?`. `{:#?}`, `{:e}` and `{:.*}` are not held.
struct Spec {
    fill: char,
    align: Option<char>,
    /// `{:+}`
    signed: bool,
    /// `{:#x}`
    prefixed: bool,
    /// `{:03}`: zeros between the sign and the digits, whatever the alignment.
    zeros: bool,
    width: usize,
    precision: Option<usize>,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Display,
    Debug,
    /// `x`, `X`, `o` or `b`.
    Radix(char),
}

/// The widest text a placeholder is printed to.
const MAX_WIDTH: usize = 256;

impl Spec {
    fn read(spec: &str, given: &Arguments<'_>) -> Option<Self> {
        let spec = spec.trim_end();
        let is_align = |letter: &char| matches!(letter, '<' | '^' | '>');
        let mut letters = spec.chars();
        let first = letters.next();
        let (fill, align, rest) = match (first, letters.next()) {
            (Some(fill), Some(align)) if is_align(&align) => (fill, Some(align), letters.as_str()),
            (Some(align), _) if is_align(&align) => {
                (' ', Some(align), spec.get(align.len_utf8()..)?)
            }
            _ => (' ', None, spec),
        };
        let (rest, kind) = match rest.strip_suffix(['?', 'x', 'X', 'o', 'b']) {
            Some(before) => (
                before,
                match rest.chars().next_back()? {
                    '?' => Kind::Debug,
                    radix => Kind::Radix(radix),
                },
            ),
            None => (rest, Kind::Display),
        };
        let (signed, rest) = match rest.strip_prefix('+') {
            Some(rest) => (true, rest),
            None => (false, rest),
        };
        let (prefixed, rest) = match rest.strip_prefix('#') {
            Some(rest) => (true, rest),
            None => (false, rest),
        };
        // `{:0$}` takes its width from the first argument.
        let (zeros, rest) = match rest.strip_prefix('0') {
            Some(after) if !after.starts_with('$') => (true, after),
            _ => (false, rest),
        };
        let (width, precision) = match rest.split_once('.') {
            Some((width, precision)) => (width, Some(given.size(precision)?)),
            None => (rest, None),
        };
        Some(Self {
            fill,
            align,
            signed,
            prefixed,
            zeros,
            width: if width.is_empty() {
                0
            } else {
                given.size(width)?
            },
            precision,
            kind,
        })
    }

    fn print(&self, value: &Operand) -> Option<String> {
        let is_number = matches!(value, Operand::Int { .. } | Operand::Float(_));
        // Neither changes how another value prints, or it is not read here.
        if (self.signed && !is_number)
            || (self.prefixed && !matches!(self.kind, Kind::Radix(_)))
            || (self.signed && self.kind == Kind::Debug)
        {
            return None;
        }
        let printed = match (self.kind, value, self.precision) {
            (Kind::Radix(radix), Operand::Int { value, ty }, None) => {
                self.in_radix(radix, *value, *ty)?
            }
            (Kind::Radix(_), ..) => return None,
            (Kind::Debug, Operand::Int { .. } | Operand::Bool(_), None) => displayed(value)?,
            // A width goes to each part of the value, or past the quotes.
            (Kind::Debug, _, None) if self.width == 0 && !self.zeros => debugged(value)?,
            (Kind::Debug, ..) => return None,
            (_, Operand::Float(value), Some(digits)) => value.rounded(digits)?,
            (_, Operand::Text(text), Some(letters)) => text.chars().take(letters).collect(),
            (_, _, Some(_)) => return None,
            (_, value, None) => displayed(value)?,
        };
        let printed = if self.signed && !printed.starts_with('-') {
            // `NaN` takes no sign.
            if printed == "NaN" {
                return None;
            }
            format!("+{printed}")
        } else {
            printed
        };
        let missing = self.width.saturating_sub(printed.chars().count());
        if self.zeros {
            if !is_number {
                return None;
            }
            let digits = printed.trim_start_matches(['-', '+']);
            let digits = if self.prefixed {
                digits.get(2..)?
            } else {
                digits
            };
            let before = printed.strip_suffix(digits)?;
            // `inf` and `NaN` take no zeros.
            return digits
                .starts_with(|digit: char| digit.is_ascii_hexdigit())
                .then(|| format!("{before}{}{digits}", "0".repeat(missing)));
        }
        let before = match self.align {
            Some('<') => 0,
            Some('^') => missing / 2,
            Some(_) => missing,
            None if is_number => missing,
            None => 0,
        };
        let fill = |count: usize| std::iter::repeat_n(self.fill, count).collect::<String>();
        Some(format!(
            "{}{printed}{}",
            fill(before),
            fill(missing - before)
        ))
    }

    /// `value` in another radix. One below zero prints the bits of its type.
    fn in_radix(&self, radix: char, value: i128, ty: Option<&'static str>) -> Option<String> {
        let value = if value < 0 {
            let (low, high) = exact_range(ty)?;
            value + (high - low + 1)
        } else {
            value
        };
        let (prefix, digits) = match radix {
            'x' => ("0x", format!("{value:x}")),
            'X' => ("0x", format!("{value:X}")),
            'o' => ("0o", format!("{value:o}")),
            _ => ("0b", format!("{value:b}")),
        };
        Some(if self.prefixed {
            format!("{prefix}{digits}")
        } else {
            digits
        })
    }
}

/// The digits of a width or a precision, up to [`MAX_WIDTH`].
fn number(digits: &str) -> Option<usize> {
    digits
        .bytes()
        .all(|digit| digit.is_ascii_digit())
        .then(|| digits.parse().ok())?
        .filter(|number| *number <= MAX_WIDTH)
}

#[cfg(test)]
mod tests;
