//! #17872: an equality over a boolean test of the owner's result.
//!
//! `assert_eq!(size(n).is_empty(), want.is_empty())` and
//! `assert_eq!(size(100).is_positive(), true)` compare one bit taken from the
//! owner's value. That is the check `assert!(size(100).is_positive())`
//! makes, which is read as a relational oracle, so spelling it through
//! `assert_eq!` must not make it an exact pin of the value: two different
//! results that answer the test alike pass on both versions.
//!
//! Lexical by intent: the reading does not consult the value fold, so it
//! also applies where one bit does separate the two versions
//! (`assert_eq!(pick(10).is_some(), true)` when the change moves `pick(10)`
//! from `None` to `Some`). That equality then reads exactly as its twin
//! `assert!(pick(10).is_some())` does, a relational check; spelling a
//! boolean check through `assert_eq!` neither raises nor lowers it.
//!
//! Narrow: only a zero-argument `is_*` method called on an
//! expression that holds the owner call. An owner that is itself the `is_*`
//! method (`assert_eq!(v.is_stable(), true)`) is the value under test and is
//! not touched.

use super::{calls_owner, equality_operands};
use crate::analysis::extract::mask_comments_and_strings;

/// Whether `assertion_text` is an equality whose operand holding the owner
/// call is a boolean `is_*()` test of that call's result.
pub(super) fn equality_reads_owner_through_boolean_test(
    assertion_text: &str,
    owner: &str,
    free_owner: bool,
) -> bool {
    let Some(operands) = equality_operands(assertion_text) else {
        return false;
    };
    operands.iter().any(|operand| {
        let masked = mask_comments_and_strings(operand);
        boolean_test_receiver(&masked)
            .is_some_and(|receiver| calls_owner(receiver, owner, free_owner))
    })
}

/// The receiver text when `operand` is `<receiver>.is_<word>()`, through any
/// enclosing parentheses, a leading `!` or a leading borrow.
fn boolean_test_receiver(operand: &str) -> Option<&str> {
    let mut text = operand.trim();
    loop {
        let stripped = text
            .strip_prefix('!')
            .or_else(|| text.strip_prefix('&'))
            .map(str::trim_start)
            .or_else(|| {
                text.strip_prefix('(')
                    .and_then(|inner| inner.strip_suffix(')'))
                    .filter(|inner| parentheses_balance(inner))
                    .map(str::trim)
            });
        match stripped {
            Some(inner) => text = inner,
            None => break,
        }
    }
    let call = text
        .strip_suffix(')')?
        .trim_end()
        .strip_suffix('(')?
        .trim_end();
    let name_start = call
        .rfind(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .map_or(0, |at| at + 1);
    let (before, name) = call.split_at(name_start);
    if !name.starts_with("is_") || name.len() == "is_".len() {
        return None;
    }
    before.trim_end().strip_suffix('.')
}

/// Whether every `)` in `text` closes a `(` opened in `text`, so stripping
/// one outer pair did not split two groups (`(a).is_x() == (b)`).
fn parentheses_balance(text: &str) -> bool {
    let mut depth = 0usize;
    for byte in text.bytes() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                let Some(next) = depth.checked_sub(1) else {
                    return false;
                };
                depth = next;
            }
            _ => {}
        }
    }
    depth == 0
}

#[cfg(test)]
mod tests;
