//! #17985: the case and trim methods of a literal-bound string, and the
//! probe inputs that tell two string or boolean expressions apart.
//!
//! `s.toLowerCase()` edited to `s` returns the same value for an input that
//! is already lower case, so an exact assertion on that input passes on both
//! versions. The evaluator folds `toLowerCase`, `toUpperCase`, `trim`,
//! `trimStart` and `trimEnd` (no arguments, not optional-chained) on a value
//! it already holds as a string. Only printable ASCII text is folded: there
//! the Rust and the JavaScript results are the same. Any other receiver,
//! method, argument or character is unsupported and keeps the verdict.
//!
//! #19680: `replace(a, b)` and `replaceAll(a, b)` with two string arguments
//! (a non-empty pattern, a replacement without `$`), and `slice(start)` /
//! `slice(start, end)` with integer bounds, fold the same way. A regex
//! pattern, a `$` replacement pattern or a fractional bound is unsupported.
//! `substring` and `substr` fold with the same bounds (#20446).

use super::{Env, Val, evaluate};
use oxc_ast::ast::{CallExpression, Expression};

pub(super) fn string_method_call(
    call: &CallExpression<'_>,
    env: &Env,
    depth: usize,
) -> Option<Val> {
    if call.optional {
        return None;
    }
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    if member.optional {
        return None;
    }
    let Val::Str(text) = evaluate(&member.object, env, depth)? else {
        return None;
    };
    if !is_plain_ascii(&text) {
        return None;
    }
    let mut arguments = Vec::with_capacity(call.arguments.len());
    for argument in &call.arguments {
        arguments.push(evaluate(argument.as_expression()?, env, depth)?);
    }
    let folded = match (member.property.name.as_str(), arguments.as_slice()) {
        ("toLowerCase", []) => text.to_ascii_lowercase(),
        ("toUpperCase", []) => text.to_ascii_uppercase(),
        ("trim", []) => text.trim_matches(' ').to_string(),
        ("trimStart", []) => text.trim_start_matches(' ').to_string(),
        ("trimEnd", []) => text.trim_end_matches(' ').to_string(),
        (method @ ("replace" | "replaceAll"), [Val::Str(pattern), Val::Str(replacement)]) => {
            if pattern.is_empty()
                || replacement.contains('$')
                || !is_plain_ascii(pattern)
                || !is_plain_ascii(replacement)
            {
                return None;
            }
            if method == "replace" {
                text.replacen(pattern.as_str(), replacement, 1)
            } else {
                text.replace(pattern.as_str(), replacement)
            }
        }
        ("slice", [Val::Num(start)]) => slice(&text, *start, None)?,
        ("slice", [Val::Num(start), Val::Num(end)]) => slice(&text, *start, Some(*end))?,
        // A negative bound reads as 0, and the smaller bound comes first.
        ("substring", [Val::Num(start)]) => slice(&text, start.max(0.0), None)?,
        ("substring", [Val::Num(start), Val::Num(end)]) => {
            let (start, end) = (start.max(0.0), end.max(0.0));
            slice(&text, start.min(end), Some(start.max(end)))?
        }
        ("substr", [Val::Num(start)]) => slice(&text, *start, None)?,
        // The second argument is a length; one from a negative start is left.
        ("substr", [Val::Num(start), Val::Num(length)]) if *start >= 0.0 => {
            slice(&text, *start, Some(start + length.max(0.0)))?
        }
        _ => return None,
    };
    Some(Val::Str(folded))
}

/// `text.slice(start, end)` for integer bounds of magnitude at most 1e9: a
/// negative bound counts from the end, both are clamped to the text, and an
/// empty range is `""`. Only plain ASCII text is sliced, where a byte is a
/// UTF-16 unit; any other text is `None`.
pub(super) fn slice(text: &str, start: f64, end: Option<f64>) -> Option<String> {
    if !is_plain_ascii(text) {
        return None;
    }
    let length = text.len();
    let signed_length = i64::try_from(length).ok()?;
    let index = |bound: f64| -> Option<usize> {
        if !bound.is_finite() || bound.fract() != 0.0 || bound.abs() > 1e9 {
            return None;
        }
        let bound = bound as i64;
        let length = signed_length;
        let at = if bound < 0 {
            (length + bound).max(0)
        } else {
            bound.min(length)
        };
        usize::try_from(at).ok()
    };
    let from = index(start)?;
    let to = match end {
        Some(end) => index(end)?,
        None => length,
    };
    Some(text.get(from..to.max(from))?.to_string())
}

/// Printable ASCII only (space through `~`): no control character, so the
/// space is the only character a trim removes.
pub(super) fn is_plain_ascii(text: &str) -> bool {
    text.chars().all(|ch| (' '..='~').contains(&ch))
}

/// The probe inputs tried in place of an asserted non-numeric argument when
/// looking for an input that separates the old and the new expression: a
/// boolean and its negation; a plain ASCII string in its other case, padded
/// with a space on each side, empty, doubled (a second match for `replace`,
/// #19680) and repeated past 64 characters (past short `slice` bounds). Any
/// other value is tried as it is.
pub(super) fn probe_axis(value: &Val) -> Vec<Val> {
    let mut axis = vec![value.clone()];
    match value {
        Val::Bool(flag) => axis.push(Val::Bool(!flag)),
        Val::Str(text) if is_plain_ascii(text) => {
            for candidate in [
                text.to_ascii_uppercase(),
                text.to_ascii_lowercase(),
                format!(" {text} "),
                String::new(),
                text.repeat(2),
                text.repeat(64usize.div_ceil(text.len().max(1)) + 1),
            ] {
                let candidate = Val::Str(candidate);
                if !axis.contains(&candidate) {
                    axis.push(candidate);
                }
            }
        }
        _ => {}
    }
    axis
}

/// #20446: for a string argument, one string longer than each length the edit
/// names (`100` in an added `.slice(0, 100)`). Only whole lengths up to
/// `LONGEST` are tried, so a probe stays cheap.
pub(super) fn longer_than_named(value: &Val, constants: &[f64]) -> Vec<Val> {
    const LONGEST: f64 = 10_000.0;
    let Val::Str(text) = value else {
        return Vec::new();
    };
    if !is_plain_ascii(text) {
        return Vec::new();
    }
    let unit = if text.is_empty() { "a" } else { text.as_str() };
    constants
        .iter()
        .filter(|named| (1.0..=LONGEST).contains(*named))
        .filter_map(|named| Some(Val::Str(unit.repeat(whole(*named)? / unit.len() + 1))))
        .collect()
}

/// `number` as a count or an index: a whole number that is not negative.
pub(super) fn whole(number: f64) -> Option<usize> {
    (number.fract() == 0.0 && number.abs() <= 1e9)
        .then_some(number as i64)
        .and_then(|number| usize::try_from(number).ok())
}

/// Re-casing digits, punctuation, or the empty string never produces a
/// letter. Try one mixed-case input without increasing the Cartesian grid.
pub(super) fn case_probe_separates(
    old: &Expression<'_>,
    new: &Expression<'_>,
    mut env: Env,
) -> bool {
    let mut changed = false;
    for (_, value) in &mut env {
        if let Val::Str(text) = value
            && is_plain_ascii(text)
            && !text.bytes().any(|byte| byte.is_ascii_alphabetic())
        {
            *text = "aB".to_owned();
            changed = true;
        }
    }
    changed
        && matches!((evaluate(old, &env, 0), evaluate(new, &env, 0)),
        (Some(a), Some(b)) if !super::same_value(&a, &b))
}
