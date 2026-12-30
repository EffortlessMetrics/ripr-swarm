//! #19658 item 3: a wrapped expected value bound to a local first.
//!
//! `let exp = format!("{:?}", make_bag(20).items);` followed by
//! `assert_eq!(format!("{:?}", c.items), exp);` compares the same two values as
//! the inline form `assert_eq!(format!("{:?}", c.items), format!("{:?}",
//! make_bag(20).items))`, which #19582 judges as the unwrapped operands. The
//! local hid the wrapper, so the comparison kept a credit the inline form
//! loses.
//!
//! This module puts the initializer back in place of such a local. It only
//! feeds the wrapped-operand refusal: the substituted text is never credited
//! on its own, so a wrong substitution can lower credit but never raise it.

use super::{
    assertion_comparison_operands, mask_comments_and_strings, owner_call_binding_let_initializer,
    twin_let_patterns, twin_tokens, whole_binding_operand,
};

/// `assert_eq!(left, right)` with each operand that is a local the test body
/// binds once, by a plain `let NAME = ..;` without `mut`, replaced by that
/// initializer (one side or both). `None` when the assertion is not an
/// `assert_eq!` or neither operand is such a local.
pub(super) fn inline_bound_operand(text: &str, body: &str) -> Option<String> {
    if !text.trim_start().starts_with("assert_eq!") {
        return None;
    }
    let [left, right] = assertion_comparison_operands(text)?;
    let (left, right) = (left.trim(), right.trim());
    let initializer = |operand: &str| {
        let name = operand.strip_prefix('&').map_or(operand, str::trim);
        (whole_binding_operand(name) && bound_once_without_mut(body, name))
            .then(|| owner_call_binding_let_initializer(body, name))
            .flatten()
            .map(|init| init.trim_end_matches(';').trim())
            .filter(|init| !init.is_empty())
    };
    match (initializer(left), initializer(right)) {
        (None, Some(init)) => Some(format!("assert_eq!({left}, {init})")),
        (Some(init), None) => Some(format!("assert_eq!({init}, {right})")),
        (Some(left_init), Some(right_init)) => {
            Some(format!("assert_eq!({left_init}, {right_init})"))
        }
        (None, None) => None,
    }
}

/// The body declares `name` with exactly one `let` pattern, and that pattern
/// is the bare name (`let name = ..`, optionally typed): no `mut`, no tuple
/// or struct pattern, no shadowing.
fn bound_once_without_mut(body: &str, name: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    let mut declared = twin_let_patterns(&masked).filter(|(_, rest)| {
        let pattern = rest.split(['=', ';']).next().unwrap_or_default();
        twin_tokens(pattern)
            .into_iter()
            .any(|(start, end)| &pattern[start..end] == name)
    });
    let Some((_, rest)) = declared.next() else {
        return false;
    };
    if declared.next().is_some() {
        return false;
    }
    let pattern = rest.split(['=', ';']).next().unwrap_or_default();
    let bare = pattern.split(':').next().unwrap_or_default().trim();
    bare == name
}
