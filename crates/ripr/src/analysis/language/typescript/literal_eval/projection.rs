//! #20317: what an exact assertion reads when its actual side wraps the
//! owner call in a part read, a rounding or a clamp.
//!
//! `expect(Math.round(tax(10))).toBe(2)` names the owner call, but `tax(10)`
//! is `2` before the edit and `2.1` after it, and both round to `2`. The
//! same holds for `greet("a b").split(" ")[0]` when only the tail of the
//! string changes. The assertion passes on both versions.
//!
//! [`projected_read`] evaluates the old and the new returned expression for
//! each owner call in the observed expression (literal arguments only), then
//! evaluates the observed expression around those values. It reads literals,
//! arithmetic, comparisons and the bitwise operators, `Math.round`, `floor`,
//! `ceil`, `trunc`, `sign`, `abs`, `min` and `max`, `parseInt`, `toFixed`,
//! `.length`, an index read, a spread into an array literal, and the string
//! and array part reads listed in [`method_value`]. Only printable ASCII
//! strings are read: there the Rust and the JavaScript results are the same.
//!
//! Everything else is unsupported and gives `None`, which keeps the reading
//! the finding had: a free identifier, any other call, a regex, an optional
//! chain, a conditional, an index or a bound that is not an integer, a read
//! past the end (it gives `undefined`), and a `toFixed` tie.
//!
//! The caller only withdraws credit on [`ProjectedRead::Hidden`], so a gap
//! here keeps credit and never adds any.

use super::{
    Env, Val, binary_value, evaluate, finite, parse_expression, parse_on_worker, same_value,
    to_text,
};
use oxc_ast::ast::{
    ArrayExpressionElement, BinaryOperator, CallExpression, Expression, UnaryOperator,
};
use std::cell::RefCell;
use std::path::Path;

/// What one observed expression reads of the changed return.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectedRead {
    /// Some owner call returns another value after the edit, and the
    /// observed expression still evaluates to the same value.
    Hidden,
    /// Every owner call returns the same value before and after the edit.
    Same,
    /// The observed expression evaluates to another value after the edit.
    Seen,
}

/// The owner and the two versions of its returned expression.
pub(crate) struct OwnerReturn<'a> {
    pub(crate) name: &'a str,
    /// Namespace receivers that resolve to the owner's module.
    pub(crate) receivers: &'a [String],
    pub(crate) params: &'a [String],
    pub(crate) old_expression: &'a str,
    pub(crate) new_expression: &'a str,
}

/// Reads `observed` on both versions; `None` when any part is outside the
/// supported subset or `observed` holds no owner call.
pub(crate) fn projected_read(
    file: &Path,
    owner: &OwnerReturn<'_>,
    observed: &str,
) -> Option<ProjectedRead> {
    if owner.params.is_empty() {
        return None;
    }
    let name = owner.name.to_string();
    let receivers = owner.receivers.to_vec();
    let params = owner.params.to_vec();
    let old = owner.old_expression.to_string();
    let new = owner.new_expression.to_string();
    let observed = observed.to_string();
    parse_on_worker(file, "", move |file, _source, allocator| {
        let old = parse_expression(file, allocator, &old)?;
        let new = parse_expression(file, allocator, &new)?;
        let observed = parse_expression(file, allocator, &observed)?;
        let read = |body: &Expression<'_>| {
            let projector = Projector {
                name: &name,
                receivers: &receivers,
                params: &params,
                body,
                calls: RefCell::new(Vec::new()),
            };
            let value = projector.project(&observed.expression, 0)?;
            Some((value, projector.calls.into_inner()))
        };
        let (old_value, old_calls) = read(&old.expression)?;
        let (new_value, new_calls) = read(&new.expression)?;
        if old_calls.is_empty() || old_calls.len() != new_calls.len() {
            return None;
        }
        let calls_agree = old_calls
            .iter()
            .zip(&new_calls)
            .all(|(old, new)| same_value(old, new));
        Some(if calls_agree {
            ProjectedRead::Same
        } else if same_value(&old_value, &new_value) {
            ProjectedRead::Hidden
        } else {
            ProjectedRead::Seen
        })
    })
    .ok()
    .flatten()
}

const MAX_DEPTH: usize = 32;

struct Projector<'e, 'a> {
    name: &'e str,
    receivers: &'e [String],
    params: &'e [String],
    /// The returned expression of the version being read.
    body: &'e Expression<'a>,
    /// The value of each owner call, in evaluation order.
    calls: RefCell<Vec<Val>>,
}

impl Projector<'_, '_> {
    fn project(&self, expression: &Expression<'_>, depth: usize) -> Option<Val> {
        if depth > MAX_DEPTH {
            return None;
        }
        let next = depth + 1;
        match expression {
            Expression::ParenthesizedExpression(inner) => self.project(&inner.expression, next),
            Expression::TSAsExpression(inner) => self.project(&inner.expression, next),
            Expression::TSSatisfiesExpression(inner) => self.project(&inner.expression, next),
            Expression::TSNonNullExpression(inner) => self.project(&inner.expression, next),
            Expression::CallExpression(call) => self.call(call, next),
            Expression::StaticMemberExpression(member) => {
                if member.optional || member.property.name != "length" {
                    return None;
                }
                match self.project(&member.object, next)? {
                    Val::Str(text) if is_plain_ascii(&text) => finite(text.len() as f64),
                    Val::Arr(items) => finite(items.len() as f64),
                    _ => None,
                }
            }
            Expression::ComputedMemberExpression(member) => {
                if member.optional {
                    return None;
                }
                let object = self.project(&member.object, next)?;
                let index = whole(&self.project(&member.expression, next)?)?;
                element(&object, index)
            }
            Expression::ArrayExpression(array) => {
                let mut items = Vec::new();
                for item in &array.elements {
                    match item {
                        ArrayExpressionElement::SpreadElement(spread) => {
                            match self.project(&spread.argument, next)? {
                                Val::Str(text) if is_plain_ascii(&text) => {
                                    items.extend(text.chars().map(|c| Val::Str(c.to_string())))
                                }
                                Val::Arr(spread) => items.extend(spread),
                                _ => return None,
                            }
                        }
                        ArrayExpressionElement::Elision(_) => return None,
                        other => items.push(self.project(other.as_expression()?, next)?),
                    }
                }
                Some(Val::Arr(items))
            }
            Expression::UnaryExpression(unary) => {
                let operand = self.project(&unary.argument, next)?;
                match (unary.operator, operand) {
                    (UnaryOperator::BitwiseNot, Val::Num(n)) => finite(f64::from(!to_int32(n))),
                    (UnaryOperator::UnaryNegation, Val::Num(n)) => finite(-n),
                    (UnaryOperator::UnaryPlus, Val::Num(n)) => finite(n),
                    (UnaryOperator::LogicalNot, Val::Bool(flag)) => Some(Val::Bool(!flag)),
                    _ => None,
                }
            }
            Expression::BinaryExpression(binary) => {
                let left = self.project(&binary.left, next)?;
                let right = self.project(&binary.right, next)?;
                if let (Val::Num(a), Val::Num(b)) = (&left, &right)
                    && let Some(bits) = bitwise(binary.operator, *a, *b)
                {
                    return finite(bits);
                }
                binary_value(binary.operator, left, right)
            }
            // A literal. Any identifier is free here and gives `None`.
            other => evaluate(other, &Vec::new(), next),
        }
    }

    fn call(&self, call: &CallExpression<'_>, depth: usize) -> Option<Val> {
        if call.optional {
            return None;
        }
        if self.is_owner_callee(&call.callee) {
            return self.owner_call(call, depth);
        }
        let mut arguments = Vec::with_capacity(call.arguments.len());
        for argument in &call.arguments {
            arguments.push(self.project(argument.as_expression()?, depth)?);
        }
        match &call.callee {
            Expression::Identifier(callee) if callee.name == "parseInt" => {
                match arguments.as_slice() {
                    [Val::Str(text)] if !has_hex_prefix(text) => parse_int(text),
                    [Val::Str(text), radix] if whole(radix) == Some(10) => parse_int(text),
                    _ => None,
                }
            }
            Expression::StaticMemberExpression(member) if !member.optional => {
                if let Expression::Identifier(object) = &member.object
                    && object.name == "Math"
                {
                    return math_value(member.property.name.as_str(), &arguments);
                }
                let receiver = self.project(&member.object, depth)?;
                method_value(&receiver, member.property.name.as_str(), &arguments)
            }
            _ => None,
        }
    }

    fn is_owner_callee(&self, callee: &Expression<'_>) -> bool {
        match callee {
            Expression::Identifier(identifier) => identifier.name == self.name,
            Expression::StaticMemberExpression(member) => {
                !member.optional
                    && member.property.name == self.name
                    && matches!(
                        &member.object,
                        Expression::Identifier(object)
                            if self.receivers.iter().any(|receiver| receiver == object.name.as_str())
                    )
            }
            _ => false,
        }
    }

    /// The owner's returned expression on the call's literal arguments.
    fn owner_call(&self, call: &CallExpression<'_>, depth: usize) -> Option<Val> {
        if call.arguments.len() != self.params.len() {
            return None;
        }
        let mut env: Env = Vec::with_capacity(self.params.len());
        for (param, argument) in self.params.iter().zip(&call.arguments) {
            let value = evaluate(argument.as_expression()?, &Vec::new(), depth)?;
            if matches!(value, Val::Arr(_)) {
                return None;
            }
            env.push((param.clone(), value));
        }
        let value = evaluate(self.body, &env, depth)?;
        if matches!(value, Val::Arr(_)) {
            return None;
        }
        self.calls.borrow_mut().push(value.clone());
        Some(value)
    }
}

fn is_plain_ascii(text: &str) -> bool {
    text.bytes().all(|byte| (0x20..0x7f).contains(&byte))
}

/// A finite integer value.
fn whole(value: &Val) -> Option<i64> {
    match value {
        Val::Num(n) if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e9 => Some(*n as i64),
        _ => None,
    }
}

/// `object[index]`; a read past the end is `undefined`, which is unsupported.
fn element(object: &Val, index: i64) -> Option<Val> {
    let index = usize::try_from(index).ok()?;
    match object {
        Val::Str(text) if is_plain_ascii(text) => text
            .get(index..index + 1)
            .map(|character| Val::Str(character.to_string())),
        Val::Arr(items) => items.get(index).cloned(),
        _ => None,
    }
}

/// JavaScript `ToInt32`.
fn to_int32(number: f64) -> i32 {
    if !number.is_finite() {
        return 0;
    }
    let wrapped = number.trunc().rem_euclid(4_294_967_296.0);
    // `wrapped` is an integer in `0..2^32`.
    u32::try_from(wrapped as i64).map_or(0, u32::cast_signed)
}

fn bitwise(operator: BinaryOperator, left: f64, right: f64) -> Option<f64> {
    use BinaryOperator as Op;
    let (a, b) = (to_int32(left), to_int32(right));
    let shift = b.cast_unsigned() & 31;
    Some(match operator {
        Op::BitwiseOR => f64::from(a | b),
        Op::BitwiseAnd => f64::from(a & b),
        Op::BitwiseXOR => f64::from(a ^ b),
        Op::ShiftLeft => f64::from(a.wrapping_shl(shift)),
        Op::ShiftRight => f64::from(a >> shift),
        Op::ShiftRightZeroFill => f64::from(a.cast_unsigned() >> shift),
        _ => return None,
    })
}

fn math_value(method: &str, arguments: &[Val]) -> Option<Val> {
    let mut numbers = Vec::with_capacity(arguments.len());
    for argument in arguments {
        match argument {
            Val::Num(number) => numbers.push(*number),
            _ => return None,
        }
    }
    let signed_zero = |result: f64, of: f64| {
        if result == 0.0 && of.is_sign_negative() {
            -0.0
        } else {
            result
        }
    };
    match (method, numbers.as_slice()) {
        ("round", [n]) => {
            let floor = n.floor();
            let rounded = if n - floor >= 0.5 { floor + 1.0 } else { floor };
            finite(signed_zero(rounded, *n))
        }
        ("floor", [n]) => finite(n.floor()),
        ("ceil", [n]) => finite(n.ceil()),
        ("trunc", [n]) => finite(n.trunc()),
        ("abs", [n]) => finite(n.abs()),
        ("sign", [n]) => finite(if *n == 0.0 { *n } else { n.signum() }),
        ("min", [first, rest @ ..]) => finite(rest.iter().fold(*first, |acc, n| acc.min(*n))),
        ("max", [first, rest @ ..]) => finite(rest.iter().fold(*first, |acc, n| acc.max(*n))),
        _ => None,
    }
}

/// Whether `parseInt(text)` without a radix reads base sixteen: `0x` or `0X`
/// after leading spaces and a sign.
fn has_hex_prefix(text: &str) -> bool {
    let text = text.trim_start_matches(' ');
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    digits.starts_with("0x") || digits.starts_with("0X")
}

/// `parseInt(text, 10)`: leading spaces, a sign, then decimal digits.
fn parse_int(text: &str) -> Option<Val> {
    if !is_plain_ascii(text) {
        return None;
    }
    let text = text.trim_start_matches(' ');
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    let digits = &digits[..end];
    // No digits is `NaN`; a long run loses precision.
    if digits.is_empty() || digits.len() > 15 {
        return None;
    }
    let number: f64 = digits.parse().ok()?;
    finite(if negative { -number } else { number })
}

/// An index as `substring` reads it: below zero is zero, past the end is
/// the length.
fn clamped(index: i64, length: usize) -> usize {
    usize::try_from(index.max(0)).map_or(length, |index| index.min(length))
}

/// A relative index as `slice` reads it, clamped to `0..=length`.
fn relative(index: i64, length: usize) -> usize {
    let length = length as i64;
    let at = if index < 0 { length + index } else { index };
    usize::try_from(at.clamp(0, length)).unwrap_or(0)
}

/// The part reads of a string, a number and an array:
///
/// - string: `slice`, `substring`, `charAt`, `at`, `charCodeAt`,
///   `indexOf(text)`, `split(separator)` with a non-empty separator,
///   `replace` and `replaceAll` of plain text, `toUpperCase`,
///   `toLowerCase`, `trim`;
/// - number: `toFixed(digits)`, `toString()`;
/// - array: `at`, `slice`, `join(separator)`.
fn method_value(receiver: &Val, method: &str, arguments: &[Val]) -> Option<Val> {
    match receiver {
        Val::Str(text) if is_plain_ascii(text) => string_value(text, method, arguments),
        Val::Num(number) => match (method, arguments) {
            ("toFixed", []) => to_fixed(*number, 0),
            ("toFixed", [digits]) => to_fixed(*number, whole(digits)?),
            ("toString", []) => to_text(receiver).map(Val::Str),
            _ => None,
        },
        Val::Arr(items) => match (method, arguments) {
            ("at", [index]) => {
                let index = whole(index)?;
                let index = if index < 0 {
                    items.len() as i64 + index
                } else {
                    index
                };
                items.get(usize::try_from(index).ok()?).cloned()
            }
            ("slice", [start]) => Some(Val::Arr(
                items[relative(whole(start)?, items.len())..].to_vec(),
            )),
            ("slice", [start, end]) => {
                let start = relative(whole(start)?, items.len());
                let end = relative(whole(end)?, items.len());
                Some(Val::Arr(items.get(start..end.max(start))?.to_vec()))
            }
            ("join", [Val::Str(separator)]) if is_plain_ascii(separator) => {
                let mut parts = Vec::with_capacity(items.len());
                for item in items {
                    parts.push(to_text(item)?);
                }
                Some(Val::Str(parts.join(separator)))
            }
            _ => None,
        },
        _ => None,
    }
}

fn string_value(text: &str, method: &str, arguments: &[Val]) -> Option<Val> {
    let length = text.len();
    let part =
        |start: usize, end: usize| Some(Val::Str(text.get(start..end.max(start))?.to_string()));
    match (method, arguments) {
        ("slice", [start]) => part(relative(whole(start)?, length), length),
        ("slice", [start, end]) => part(
            relative(whole(start)?, length),
            relative(whole(end)?, length),
        ),
        ("substring", [start]) => part(clamped(whole(start)?, length), length),
        ("substring", [start, end]) => {
            let start = clamped(whole(start)?, length);
            let end = clamped(whole(end)?, length);
            part(start.min(end), start.max(end))
        }
        ("charAt", [index]) => {
            let index = whole(index)?;
            Some(
                usize::try_from(index)
                    .ok()
                    .and_then(|index| text.get(index..index + 1))
                    .map_or_else(|| Val::Str(String::new()), |c| Val::Str(c.to_string())),
            )
        }
        ("at", [index]) => {
            let index = whole(index)?;
            let index = if index < 0 {
                length as i64 + index
            } else {
                index
            };
            element(&Val::Str(text.to_string()), index)
        }
        ("charCodeAt", [index]) => {
            let index = usize::try_from(whole(index)?).ok()?;
            finite(f64::from(*text.as_bytes().get(index)?))
        }
        ("indexOf", [Val::Str(needle)]) if is_plain_ascii(needle) => {
            finite(text.find(needle.as_str()).map_or(-1.0, |at| at as f64))
        }
        ("split", [Val::Str(separator)]) if !separator.is_empty() && is_plain_ascii(separator) => {
            Some(Val::Arr(
                text.split(separator.as_str())
                    .map(|piece| Val::Str(piece.to_string()))
                    .collect(),
            ))
        }
        (method @ ("replace" | "replaceAll"), [Val::Str(pattern), Val::Str(replacement)]) => {
            if pattern.is_empty()
                || replacement.contains('$')
                || !is_plain_ascii(pattern)
                || !is_plain_ascii(replacement)
            {
                return None;
            }
            Some(Val::Str(if method == "replace" {
                text.replacen(pattern.as_str(), replacement, 1)
            } else {
                text.replace(pattern.as_str(), replacement)
            }))
        }
        ("toUpperCase", []) => Some(Val::Str(text.to_ascii_uppercase())),
        ("toLowerCase", []) => Some(Val::Str(text.to_ascii_lowercase())),
        ("trim", []) => Some(Val::Str(text.trim_matches(' ').to_string())),
        _ => None,
    }
}

/// `number.toFixed(digits)`. A value that sits exactly between two results
/// is unsupported: JavaScript and Rust break that tie differently.
fn to_fixed(number: f64, digits: i64) -> Option<Val> {
    if !(0..=20).contains(&digits) || !number.is_finite() || number.abs() >= 1e15 {
        return None;
    }
    let scaled = number.abs() * 10f64.powi(i32::try_from(digits).ok()?);
    let digits = usize::try_from(digits).ok()?;
    if (scaled.fract() - 0.5).abs() < 1e-9 {
        return None;
    }
    let text = format!("{number:.digits$}");
    // JavaScript prints `-0.4.toFixed(0)` as `-0` and `(-0).toFixed(0)` as `0`.
    if number == 0.0 && text.starts_with('-') {
        return Some(Val::Str(text.trim_start_matches('-').to_string()));
    }
    Some(Val::Str(text))
}

#[cfg(test)]
mod tests;
