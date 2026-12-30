//! #21014, #21438: what `format!` prints for the values the evaluation holds.

use super::Operand;
use super::body_owner::bracketed;
use super::{parse_operand, plain_name};
use ra_ap_syntax::ast;

/// The text of `format!("v{} {name:03}", n + 2)`. A placeholder that takes its
/// argument by number, or that [`Spec`] does not hold, leaves the text unread.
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
            let value = if name.is_empty() {
                arguments.next()
            } else {
                parse_operand(name).filter(|name| plain_name(name).is_some())
            };
            text.push_str(&Spec::read(spec)?.print(&eval(value)?)?);
            rest = after;
        }
    }
    text.push_str(rest);
    arguments.next().is_none().then_some(Operand::Text(text))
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

/// What stands after the `:` of a placeholder: `03`, `>5`, `*^9`, `.2` or `?`.
/// A sign, `#`, another radix and a width taken from an argument are not held.
struct Spec {
    fill: char,
    align: Option<char>,
    /// `{:03}`: zeros between the sign and the digits, whatever the alignment.
    zeros: bool,
    width: usize,
    precision: Option<usize>,
    debug: bool,
}

/// The widest text a placeholder is printed to.
const MAX_WIDTH: usize = 256;

impl Spec {
    fn read(spec: &str) -> Option<Self> {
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
        let (rest, debug) = match rest.strip_suffix('?') {
            Some(rest) => (rest, true),
            None => (rest, false),
        };
        let (width, precision) = match rest.split_once('.') {
            Some((width, precision)) => (width, Some(number(precision)?)),
            None => (rest, None),
        };
        let zeros = width.starts_with('0');
        Some(Self {
            fill,
            align,
            zeros,
            width: if width.is_empty() { 0 } else { number(width)? },
            precision,
            debug,
        })
    }

    fn print(&self, value: &Operand) -> Option<String> {
        let is_number = matches!(value, Operand::Int { .. } | Operand::Float(_));
        // `{:?}` quotes a text and prints a float its own way.
        if self.debug && !matches!(value, Operand::Int { .. } | Operand::Bool(_)) {
            return None;
        }
        let printed = match (value, self.precision) {
            (Operand::Float(value), Some(digits)) => value.rounded(digits)?,
            (Operand::Text(text), Some(letters)) => text.chars().take(letters).collect(),
            (_, Some(_)) => return None,
            (value, None) => displayed(value)?,
        };
        let missing = self.width.saturating_sub(printed.chars().count());
        if self.zeros {
            if !is_number {
                return None;
            }
            let (sign, digits) = match printed.strip_prefix('-') {
                Some(digits) => ("-", digits),
                None => ("", printed.as_str()),
            };
            // `inf` and `NaN` take no zeros.
            return digits
                .starts_with(|digit: char| digit.is_ascii_digit())
                .then(|| format!("{sign}{}{digits}", "0".repeat(missing)));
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
