//! A returned equality of two parameters whose strictness alone changed
//! (`return a == b;` to `return a === b;`, #22428).
//!
//! Both versions answer alike for every pair of values but the ones that are
//! loosely and not strictly equal (`1` and `"1"`, `null` and `undefined`), so
//! an exact assertion on `f(1, 1)` passes on both. Credit needs an observed
//! call whose two literal arguments are such a pair. The comparison against a
//! constant (`d == null`) is the #20481 reader's; this one reads only two
//! parameters compared with each other. Any argument it cannot read is no
//! witness, so the rule fails closed toward `weakly_exposed`.

use super::dropped_operand_guard::ts_erase_type_only_syntax;
use super::ts_mask_literals_and_comments;

/// The changed comparison: `left` and `right` name two parameters.
pub(super) struct StrictnessPair {
    left: String,
    right: String,
    /// The operator of the new version.
    new_operator: &'static str,
}

impl StrictnessPair {
    /// The pair when `old` and `new` are each `<param> OP <param>` with the
    /// same two parameters and operators that differ only in strictness.
    pub(super) fn read(old: &str, new: &str, params: &[String]) -> Option<Self> {
        let (old_left, old_operator, old_right) = split_equality(old)?;
        let (new_left, new_operator, new_right) = split_equality(new)?;
        if old_left != new_left || old_right != new_right || old_left == old_right {
            return None;
        }
        if loose_form(old_operator) != loose_form(new_operator) || old_operator == new_operator {
            return None;
        }
        let is_param = |name: &str| params.iter().filter(|param| *param == name).count() == 1;
        if !is_param(old_left) || !is_param(old_right) {
            return None;
        }
        Some(Self {
            left: old_left.to_owned(),
            right: old_right.to_owned(),
            new_operator,
        })
    }

    /// The two compared parameters.
    pub(super) fn operands(&self) -> [&str; 2] {
        [&self.left, &self.right]
    }

    /// Whether a call with these positional `arguments` tells the versions
    /// apart: its two values are literals that are loosely and not strictly
    /// equal.
    pub(super) fn call_separates(&self, params: &[String], arguments: &[String]) -> bool {
        if arguments
            .iter()
            .any(|argument| argument.trim_start().starts_with("..."))
        {
            return false;
        }
        let value = |name: &str| -> Option<Value> {
            let at = params.iter().position(|param| param == name)?;
            match arguments.get(at) {
                Some(argument) => parse_value(argument),
                // A missing argument is `undefined` unless the parameter has a
                // default, which the caller does not show here.
                None => None,
            }
        };
        match (value(&self.left), value(&self.right)) {
            (Some(left), Some(right)) => loosely_not_strictly_equal(&left, &right) == Some(true),
            _ => false,
        }
    }

    /// The finding line for an edit no observed call tells apart.
    pub(super) fn limitation(&self, owner_name: &str) -> String {
        let (left, right) = (&self.left, &self.right);
        let operator = self.new_operator;
        let other = if operator.len() == 3 {
            &operator[..2]
        } else {
            match operator {
                "==" => "===",
                _ => "!==",
            }
        };
        format!(
            "The change to `{owner_name}` only turns `{left} {other} {right}` into `{left} {operator} {right}`. Both versions give the same answer unless `{left}` and `{right}` are loosely but not strictly equal, such as `1` and `\"1\"` or `null` and `undefined`, and no related test call passes such a pair. Add a test that calls `{owner_name}` with such a pair and asserts the result."
        )
    }
}

/// The expression of a line that is one `return <expression>;` statement.
pub(super) fn returned_expression(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix("return")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let expression = rest
        .trim()
        .strip_suffix(';')
        .unwrap_or(rest.trim())
        .trim_end();
    let masked = ts_mask_literals_and_comments(expression);
    (!expression.is_empty() && !masked.contains([';', '{', '}'])).then_some(expression)
}

fn loose_form(operator: &str) -> &str {
    match operator {
        "===" => "==",
        "!==" => "!=",
        other => other,
    }
}

/// `left OP right` with exactly one equality operator and two plain
/// identifiers as operands.
fn split_equality(expression: &str) -> Option<(&str, &'static str, &str)> {
    let expression = expression.trim();
    let masked = ts_mask_literals_and_comments(expression);
    if masked.len() != expression.len() {
        return None;
    }
    let mut found = None;
    let bytes = masked.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let operator = match (bytes[at], bytes.get(at + 1), bytes.get(at + 2)) {
            (b'=', Some(b'='), Some(b'=')) => "===",
            (b'!', Some(b'='), Some(b'=')) => "!==",
            (b'=', Some(b'='), _) => "==",
            (b'!', Some(b'='), _) => "!=",
            _ => {
                at += 1;
                continue;
            }
        };
        if found.is_some() {
            return None;
        }
        found = Some((at, operator));
        at += operator.len();
    }
    let (at, operator) = found?;
    let left = expression[..at].trim();
    let right = expression[at + operator.len()..].trim();
    (is_identifier(left) && is_identifier(right)).then_some((left, operator, right))
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || matches!(first, '_' | '$'))
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
        && !matches!(
            text,
            "undefined" | "null" | "true" | "false" | "NaN" | "Infinity" | "this"
        )
}

/// A literal call argument.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Num(f64),
    Str(String),
    Bool(bool),
    Null,
    Undefined,
}

fn parse_value(argument: &str) -> Option<Value> {
    let erased = ts_erase_type_only_syntax(argument);
    let text = without_casts(&erased)?;
    match text {
        "true" => return Some(Value::Bool(true)),
        "false" => return Some(Value::Bool(false)),
        "null" => return Some(Value::Null),
        "undefined" => return Some(Value::Undefined),
        _ => {}
    }
    let bytes = text.as_bytes();
    if let (Some(&first), Some(&last)) = (bytes.first(), bytes.last())
        && text.len() >= 2
        && first == last
        && matches!(first, b'"' | b'\'')
    {
        let inner = &text[1..text.len() - 1];
        // Escapes and a quote inside are left unread.
        return (!inner.contains(['\\', '"', '\'']) && inner.is_ascii())
            .then(|| Value::Str(inner.to_owned()));
    }
    decimal(text).map(Value::Num)
}

/// `argument` without the wrappers that leave its value alone: outer
/// parentheses and an angle cast `<T>x`, any number of times. `as T`,
/// `satisfies T` and `x!` are erased by the caller.
fn without_casts(argument: &str) -> Option<&str> {
    let mut text = argument.trim();
    for _ in 0..8 {
        if let Some(inner) = text
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
            && parentheses_balance(inner)
        {
            text = inner.trim();
            continue;
        }
        if let Some(rest) = text.strip_prefix('<') {
            let close = rest.find('>')?;
            let type_text = &rest[..close];
            if type_text.trim().is_empty()
                || !type_text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || " _$|.[]".contains(c))
            {
                return None;
            }
            text = rest[close + 1..].trim();
            continue;
        }
        return Some(text);
    }
    None
}

/// Every `(` in `text` outside literals closes inside it, in order.
fn parentheses_balance(text: &str) -> bool {
    let masked = ts_mask_literals_and_comments(text);
    let mut depth = 0usize;
    for c in masked.chars() {
        match c {
            '(' => depth += 1,
            ')' => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0
}

/// A plain decimal numeral, optionally signed: digits, an optional fraction
/// and an optional exponent. Anything else (hex, separators, `Infinity`) is
/// unread.
fn decimal(text: &str) -> Option<f64> {
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(at) => (&unsigned[..at], Some(&unsigned[at + 1..])),
        None => (unsigned, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if (whole.is_empty() && fraction.is_empty()) || !digits(whole) || !digits(fraction) {
        return None;
    }
    if let Some(exponent) = exponent {
        let exponent = exponent.strip_prefix(['-', '+']).unwrap_or(exponent);
        if exponent.is_empty() || !digits(exponent) {
            return None;
        }
    }
    // A leading zero before more digits is legacy octal in sloppy code.
    if whole.len() > 1 && whole.starts_with('0') {
        return None;
    }
    text.parse::<f64>().ok().filter(|value| value.is_finite())
}

/// JavaScript's `ToNumber` of a string, when it is certain: surrounding
/// whitespace is ignored, an empty string is `0`, a plain decimal is its
/// value, and text that is no numeral at all is `NaN` (`None` inside
/// `Some`). Hex, binary, octal and `Infinity` spellings are not read.
fn string_to_number(text: &str) -> Option<Option<f64>> {
    if !text.is_ascii() {
        return None;
    }
    let trimmed = text.trim_matches([' ', '\t', '\n', '\r', '\u{b}', '\u{c}']);
    if trimmed.is_empty() {
        return Some(Some(0.0));
    }
    let lower = trimmed.to_ascii_lowercase();
    let unsigned = lower.trim_start_matches(['-', '+']);
    if unsigned.starts_with("0x")
        || unsigned.starts_with("0b")
        || unsigned.starts_with("0o")
        || unsigned.starts_with("infinity")
    {
        return None;
    }
    match decimal(trimmed) {
        Some(value) => Some(Some(value)),
        // `decimal` refuses a leading zero, which `ToNumber` reads as
        // decimal; leave that unread rather than call it `NaN`.
        None if trimmed.bytes().any(|byte| byte.is_ascii_digit()) => None,
        None => Some(None),
    }
}

fn to_number(value: &Value) -> Option<Option<f64>> {
    match value {
        Value::Num(number) => Some(Some(*number)),
        Value::Bool(flag) => Some(Some(if *flag { 1.0 } else { 0.0 })),
        Value::Str(text) => string_to_number(text),
        Value::Null | Value::Undefined => None,
    }
}

/// `Some(true)` when `a == b` holds and `a === b` does not, by the
/// abstract-equality steps for these primitive kinds; `None` when a step is
/// not certain.
fn loosely_not_strictly_equal(a: &Value, b: &Value) -> Option<bool> {
    use Value::*;
    if std::mem::discriminant(a) == std::mem::discriminant(b) {
        // Same kind: `==` is `===`.
        return Some(false);
    }
    match (a, b) {
        (Null, Undefined) | (Undefined, Null) => Some(true),
        (Null | Undefined, _) | (_, Null | Undefined) => Some(false),
        _ => {
            let (Some(left), Some(right)) = (to_number(a)?, to_number(b)?) else {
                // `NaN` equals nothing.
                return Some(false);
            };
            // Exact numeric equality, as `==` compares; `0` and `-0` are equal.
            Some(left.partial_cmp(&right) == Some(std::cmp::Ordering::Equal))
        }
    }
}

#[cfg(test)]
mod tests;
