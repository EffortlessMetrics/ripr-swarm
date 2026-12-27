//! #21130: a result-side assertion on a direct owner call observes a changed
//! predicate.
//!
//! RIPR-SPEC-0227 names `assert!(owner(..).is_err())`, `assert!(owner(..).is_ok())`,
//! their negations and `assert!(matches!(owner(..), Err(_)))` as result-side
//! oracles: they read which side the owner returned, which is where a guard
//! predicate's change goes. They are weak (rule 2) unless rule 3 pairs them
//! on both sides of the guard's edge. Before this module such an assertion
//! matched a predicate probe only by accident: it was the test's one
//! assertion, or it repeated a token of the changed line, and a numeric
//! literal shorter than three characters is no token. So `n >= 10` read
//! "no assertion observes the changed value" where `n >= 100` read `exposed`.
//!
//! Only the whole assertion condition counts, and only when its receiver is
//! exactly one bare call of the owner: a result-side check of another
//! function's result, of a local, or of a larger expression observes nothing
//! here.

use super::{group_end, is_whole_owner_call, split_top_level_arguments};

/// Whether `assertion` is `assert!(<condition>)` whose condition is a
/// result-side check of one bare `owner(..)` call: `.is_err()`, `.is_ok()`,
/// `.is_some()` or `.is_none()` on it, optionally negated, or
/// `matches!(owner(..), Err(_) | Ok(_) | Some(_) | None)` with `_` or `..`.
pub(super) fn observes_owner_result_side(assertion: &str, owner: &str) -> bool {
    let Some(condition) = assert_condition(assertion) else {
        return false;
    };
    let mut condition = condition.trim();
    while let Some(rest) = condition.strip_prefix('!') {
        condition = rest.trim_start();
    }
    let condition = strip_outer_parentheses(condition);
    if let Some(receiver) = ["is_err", "is_ok", "is_some", "is_none"]
        .iter()
        .find_map(|method| {
            let receiver = condition.strip_suffix("()")?.trim_end();
            let receiver = receiver.strip_suffix(method)?.trim_end();
            receiver.strip_suffix('.')
        })
    {
        return is_whole_owner_call(strip_outer_parentheses(receiver.trim()), owner);
    }
    let Some(arguments) = condition
        .strip_prefix("matches!")
        .map(str::trim_start)
        .and_then(whole_group_inner)
    else {
        return false;
    };
    let Some(arguments) = split_top_level_arguments(arguments) else {
        return false;
    };
    let [scrutinee, pattern] = arguments.as_slice() else {
        return false;
    };
    matches!(
        pattern.split_whitespace().collect::<String>().as_str(),
        "Err(_)" | "Err(..)" | "Ok(_)" | "Ok(..)" | "Some(_)" | "Some(..)" | "None"
    ) && is_whole_owner_call(strip_outer_parentheses(scrutinee.trim()), owner)
}

/// The first argument of a one-condition `assert!(..)` statement.
fn assert_condition(assertion: &str) -> Option<&str> {
    let statement = assertion.trim().trim_end_matches(';').trim_end();
    let group = statement.strip_prefix("assert!")?.trim_start();
    let arguments = split_top_level_arguments(whole_group_inner(group)?)?;
    arguments.first().copied()
}

/// The text inside `text` when all of it is one parenthesized group.
fn whole_group_inner(text: &str) -> Option<&str> {
    (text.starts_with('(') && group_end(text, 0) == Some(text.len().checked_sub(1)?))
        .then(|| &text[1..text.len() - 1])
}

/// `text` with any parentheses that wrap all of it removed.
fn strip_outer_parentheses(mut text: &str) -> &str {
    while let Some(inner) = whole_group_inner(text) {
        text = inner.trim();
    }
    text
}

#[cfg(test)]
mod tests;
