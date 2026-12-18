//! #17872: a value-collapsing call between the changed part of a tail and
//! the owner's return value.
//!
//! An exact pin on the owner's whole result reads a changed tail as observed
//! because the tail's value comes through the changed part. That holds while
//! every step from the changed part up to the tail keeps different inputs
//! different. A collapsing step does not:
//!
//! ```text
//! from_usize(current + 1).max(Some(9)).unwrap()     // edit: current + 2
//! assert_eq!(increment(100), 9);
//! ```
//!
//! Both versions hand `max` a `None`, so the test passes on the code before
//! and after the change. The same goes for `min`, `clamp`, the saturating
//! methods, `%`, `abs`, and a predicate or length taken of the changed value.
//!
//! Where the both-versions fold evaluates the owner, it already tells a call
//! that separates the versions from one that does not, so that reading
//! stands. Where it cannot (a call to another function, an `Option`
//! receiver, a pointer-width integer), a collapsing step around the changed
//! part leaves the pin unconfirmed. This can only withhold credit.

use crate::analysis::classify::changed_span::ChangedSpan;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use ra_ap_syntax::{AstNode, SyntaxNode, ast};

/// Methods (and same-named functions such as `cmp::max`) that map many
/// inputs to one output on ordinary values.
const COLLAPSING_CALLS: &[&str] = &[
    "abs",
    "clamp",
    "cmp",
    "contains",
    "count",
    "ends_with",
    "eq",
    "ge",
    "gt",
    "le",
    "len",
    "lt",
    "max",
    "min",
    "ne",
    "partial_cmp",
    "rem_euclid",
    "saturating_add",
    "saturating_div",
    "saturating_mul",
    "saturating_pow",
    "saturating_sub",
    "signum",
    "starts_with",
    "unsigned_abs",
];

/// Whether the part of the changed tail `expression` that differs from its
/// old text `before` passes through a collapsing step on its way to the
/// tail's value, while the both-versions fold does not evaluate `owner`.
/// Without a paired old text nothing is localized and the tail keeps its
/// reading.
pub(super) fn change_may_collapse_unproven(
    owner: &FunctionSummary,
    expression: &str,
    before: Option<&str>,
    index: &RustIndex,
) -> bool {
    let Some(before) = before else {
        return false;
    };
    if !changed_part_may_collapse(expression, before) {
        return false;
    }
    let integer_names_trusted = super::owner_file_keeps_integer_names(owner, index);
    !crate::analysis::test_grip_evidence::PointerReturnChange::new(
        owner,
        Some(before),
        expression,
        integer_names_trusted,
    )
    .is_some_and(|change| change.folds_both_versions())
}

/// Whether a collapsing step encloses the part of `expression` that differs
/// from `before`. A tail that cannot be read as one expression is searched
/// whole, so a collapsing call anywhere in it counts. A rewrite of the whole
/// tail is not localized and returns `false`.
pub(in crate::analysis::classify) fn changed_part_may_collapse(
    expression: &str,
    before: &str,
) -> bool {
    let Some(span) = ChangedSpan::of(expression, Some(before)) else {
        return names_collapsing_call(&mask_comments_and_strings(expression))
            || names_collapsing_call(&mask_comments_and_strings(before));
    };
    // #18209: a rewrite of the whole tail (`name.len() >= 2` to
    // `2 <= name.len()`, an `if`/`else` to `(hi - lo).abs()`) has no changed
    // part inside a step: nothing is localized, so the tail keeps its
    // reading.
    if span.covering == span.tail && squeeze(&span.removed) == squeeze(before) {
        return false;
    }
    // The removed text may itself have been the collapsing step
    // (`x.min(4)` to `x`), which the new tail no longer shows.
    names_collapsing_call(&mask_comments_and_strings(&span.removed))
        || std::iter::once(span.covering.clone())
            .chain(span.enclosing().into_iter().map(|(ancestor, _)| ancestor))
            .any(|node| is_collapsing_step(&node))
}

/// `text` without whitespace, a trailing `;` or a leading `return`, so a
/// removed span can be compared with the whole old tail.
fn squeeze(text: &str) -> String {
    let text = text.trim().trim_end_matches(';').trim();
    let text = text.strip_prefix("return ").unwrap_or(text);
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

/// A call to a collapsing method or function, a `%`, or a predicate method
/// (`is_*`).
fn is_collapsing_step(node: &SyntaxNode) -> bool {
    if let Some(binary) = ast::BinExpr::cast(node.clone()) {
        return binary.op_token().is_some_and(|op| op.text() == "%");
    }
    let name = if let Some(method) = ast::MethodCallExpr::cast(node.clone()) {
        method.name_ref().map(|name| name.text().to_string())
    } else if let Some(call) = ast::CallExpr::cast(node.clone()) {
        match call.expr() {
            Some(ast::Expr::PathExpr(path)) => path
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .map(|name| name.text().to_string()),
            _ => None,
        }
    } else {
        None
    };
    name.is_some_and(|name| collapsing_name(&name))
}

fn collapsing_name(name: &str) -> bool {
    COLLAPSING_CALLS.contains(&name) || name.starts_with("is_")
}

/// Whether `masked` calls a collapsing name (`name(`) or holds a `%`.
fn names_collapsing_call(masked: &str) -> bool {
    if masked.contains('%') {
        return true;
    }
    let bytes = masked.as_bytes();
    let mut start = None;
    for (index, byte) in bytes.iter().enumerate() {
        let word = byte.is_ascii_alphanumeric() || *byte == b'_';
        match (start, word) {
            (None, true) => start = Some(index),
            (Some(from), false) => {
                if masked[index..].trim_start().starts_with('(')
                    && collapsing_name(&masked[from..index])
                {
                    return true;
                }
                start = None;
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests;
