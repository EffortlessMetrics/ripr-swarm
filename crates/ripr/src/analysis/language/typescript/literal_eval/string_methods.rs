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

use super::{Env, Val, evaluate};
use oxc_ast::ast::{CallExpression, Expression};

pub(super) fn string_method_call(
    call: &CallExpression<'_>,
    env: &Env,
    depth: usize,
) -> Option<Val> {
    if call.optional || !call.arguments.is_empty() {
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
    let folded = match member.property.name.as_str() {
        "toLowerCase" => text.to_ascii_lowercase(),
        "toUpperCase" => text.to_ascii_uppercase(),
        "trim" => text.trim_matches(' ').to_string(),
        "trimStart" => text.trim_start_matches(' ').to_string(),
        "trimEnd" => text.trim_end_matches(' ').to_string(),
        _ => return None,
    };
    Some(Val::Str(folded))
}

/// Printable ASCII only (space through `~`): no control character, so the
/// space is the only character a trim removes.
fn is_plain_ascii(text: &str) -> bool {
    text.chars().all(|ch| (' '..='~').contains(&ch))
}

/// The probe inputs tried in place of an asserted non-numeric argument when
/// looking for an input that separates the old and the new expression: a
/// boolean and its negation; a plain ASCII string in its other case, padded
/// with a space on each side, and empty. Any other value is tried as it is.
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
