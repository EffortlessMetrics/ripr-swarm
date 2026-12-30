//! `format!` with literal widths and precisions, for [`super`].

use super::{Integer, MAX_LENGTH, Names, StdValue, evaluate, literal_value};
use ra_ap_syntax::ast;

/// The text `format!(items..)` builds, or `None` for a piece that is not read:
/// a named or `$` argument, `{:?}`, `{:#x}` or a value without a plain display.
pub(super) fn formatted(
    items: &ast::ArrayExpr,
    names: &Names<'_>,
    depth: usize,
) -> Option<StdValue> {
    let ast::ArrayExprKind::ElementList(items) = items.kind() else {
        return None;
    };
    let mut items = items;
    let Some(ast::Expr::Literal(template)) = items.next() else {
        return None;
    };
    let StdValue::Text(template) = literal_value(&template)? else {
        return None;
    };
    let arguments = items
        .map(|item| evaluate(&item, names, depth + 1))
        .collect::<Option<Vec<_>>>()?;
    let mut out = String::new();
    let mut implicit = 0usize;
    let mut rest = template.as_str();
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(rest.get(..at)?);
        let (brace, after) = rest.get(at..)?.split_at_checked(1)?;
        // `{{` and `}}` are the braces themselves.
        if let Some(after) = after.strip_prefix(brace) {
            out.push_str(brace);
            rest = after;
            continue;
        }
        if brace == "}" {
            return None;
        }
        let (piece, after) = after.split_once('}')?;
        let (argument, spec) = piece.split_once(':').unwrap_or((piece, ""));
        let value = match argument.trim() {
            "" => {
                implicit += 1;
                arguments.get(implicit - 1)?.clone()
            }
            digits if digits.bytes().all(|byte| byte.is_ascii_digit()) => {
                arguments.get(digits.parse::<usize>().ok()?)?.clone()
            }
            name => names.value(name, depth)?,
        };
        out.push_str(&Spec::read(spec)?.apply(&value)?);
        if out.len() > MAX_LENGTH {
            return None;
        }
        rest = after;
    }
    out.push_str(rest);
    Some(StdValue::Text(out))
}

/// `[[fill]align][sign][0][width][.precision][type]`.
#[derive(Default)]
struct Spec {
    fill: Option<char>,
    align: Option<char>,
    plus: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
    radix: Option<char>,
}

impl Spec {
    fn read(text: &str) -> Option<Self> {
        let mut spec = Self::default();
        let mut rest = text.trim_end();
        let mut characters = text.chars();
        let (first, second) = (characters.next(), characters.next());
        let is_align = |character: Option<char>| matches!(character, Some('<' | '^' | '>'));
        if is_align(second) {
            (spec.fill, spec.align) = (first, second);
        } else if is_align(first) {
            spec.align = first;
        }
        if spec.align.is_some() {
            rest = rest.get(spec.fill.map_or(0, char::len_utf8) + 1..)?;
        }
        if let Some(after) = rest.strip_prefix('+') {
            (spec.plus, rest) = (true, after);
        }
        if let Some(after) = rest.strip_prefix('0') {
            (spec.zero, rest) = (true, after);
        }
        let number = |text: &str| {
            let end = text
                .find(|character: char| !character.is_ascii_digit())
                .unwrap_or(text.len());
            (text.get(..end)?.parse::<usize>().ok()).map(|value| (value, end))
        };
        if let Some((width, end)) = number(rest) {
            (spec.width, rest) = (width, rest.get(end..)?);
        }
        if let Some(after) = rest.strip_prefix('.') {
            let (precision, end) = number(after)?;
            (spec.precision, rest) = (Some(precision), after.get(end..)?);
        }
        match rest {
            "" => {}
            "x" | "X" | "o" | "b" => spec.radix = rest.chars().next(),
            _ => return None,
        }
        (spec.width <= MAX_LENGTH).then_some(spec)
    }

    fn apply(&self, value: &StdValue) -> Option<String> {
        let text = match value {
            StdValue::Int(integer) => return self.integer(integer),
            StdValue::Text(text) => text.clone(),
            StdValue::Char(character) => character.to_string(),
            StdValue::Bool(value) => value.to_string(),
            _ => return None,
        };
        // What the sign and zero flags do to a text is not read.
        if self.plus || self.zero || self.radix.is_some() {
            return None;
        }
        let text = match self.precision {
            Some(precision) => text.chars().take(precision).collect(),
            None => text,
        };
        Some(self.pad(text, '<'))
    }

    fn integer(&self, integer: &Integer) -> Option<String> {
        let value = integer.value;
        if self.precision.is_some() || (self.radix.is_some() && value < 0) {
            return None;
        }
        let digits = match self.radix {
            Some('x') => format!("{value:x}"),
            Some('X') => format!("{value:X}"),
            Some('o') => format!("{value:o}"),
            Some('b') => format!("{value:b}"),
            _ => value.unsigned_abs().to_string(),
        };
        let sign = match (value < 0, self.plus) {
            (true, _) => "-",
            (false, true) => "+",
            (false, false) => "",
        };
        if self.zero {
            // Zeros go between the sign and the digits, whatever the
            // alignment says.
            let zeros = self.width.saturating_sub(sign.len() + digits.len());
            return Some(format!("{sign}{}{digits}", "0".repeat(zeros)));
        }
        Some(self.pad(format!("{sign}{digits}"), '>'))
    }

    fn pad(&self, text: String, default: char) -> String {
        let missing = self.width.saturating_sub(text.chars().count());
        let before = match self.align.unwrap_or(default) {
            '>' => missing,
            '^' => missing / 2,
            _ => 0,
        };
        let fill = self.fill.unwrap_or(' ').to_string();
        format!(
            "{}{text}{}",
            fill.repeat(before),
            fill.repeat(missing - before)
        )
    }
}
