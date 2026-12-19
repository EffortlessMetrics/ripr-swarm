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
//!
//! #19662: an owner that names a module integer const
//! (`(BASE_MS * 2u64.pow(attempt)).min(5_000)`) is read by the same fold once
//! the const is read as its literal, under the refusals of the
//! invisible-change reading (#17347). The comparison built that way is the
//! one the pin keeps for its per-call readings. It is also the only thing
//! admitting that pin, so it credits a call just where it evaluates both
//! versions there and they differ: a variable argument, a loop binding or a
//! call both versions answer alike stays unpinned, as before the const was
//! read.

use crate::analysis::classify::changed_span::ChangedSpan;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use crate::analysis::test_grip_evidence::PointerReturnChange;
use crate::domain::Probe;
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

/// The owner's before/after comparison for the per-call readings. Where the
/// plain owner text does not fold on both versions, #19662 reads the module
/// integer consts it names as their literals and keeps that comparison when
/// it folds, so the collapse gate and every per-call refusal evaluate the
/// same two versions. A comparison built from consts credits only a call it
/// evaluates as separating (`PointerReturnChange::refuses_call`). The caller asks only once a collapsing step encloses
/// the changed part ([`changed_part_may_collapse`]); a comparison that does
/// not fold on both versions leaves the pin unconfirmed. Without the diff's lines the plain comparison stands.
pub(super) fn both_versions_change(
    probe: &Probe,
    owner: &FunctionSummary,
    index: &RustIndex,
    owner_file_changed_lines: Option<&[usize]>,
    owner_old_body: Option<&str>,
) -> Option<PointerReturnChange> {
    let integer_names_trusted = super::owner_file_keeps_integer_names(owner, index);
    let before = probe.before.as_deref();
    let baseline = before.map(|before| {
        crate::analysis::test_grip_evidence::both_versions_baseline_owner_body(
            owner,
            before,
            &probe.expression,
            probe.location.line,
            owner_old_body,
            owner_file_changed_lines,
        )
    });
    let baseline_ref = baseline.as_deref();
    let plain = PointerReturnChange::new_with_baseline(
        owner,
        before,
        &probe.expression,
        integer_names_trusted,
        baseline_ref,
    );
    if plain
        .as_ref()
        .is_some_and(PointerReturnChange::folds_both_versions)
    {
        return plain;
    }
    owner_file_changed_lines
        .and_then(|changed_lines| {
            PointerReturnChange::with_module_constants(
                owner,
                probe.before.as_deref(),
                &probe.expression,
                index,
                || {
                    let file = index.files().get(&owner.file)?;
                    Some(&*file.data().source)
                },
                changed_lines,
            )
        })
        .filter(PointerReturnChange::folds_both_versions)
        .or(plain)
}

/// #17872: whether a collapsing step around the changed part leaves the fold
/// unproven on both versions (#19786: untrusted integer spellings included).
#[cfg(test)]
fn change_may_collapse_unproven(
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
    !PointerReturnChange::new(owner, Some(before), expression, integer_names_trusted)
        .is_some_and(|change| change.folds_both_versions())
}

/// The `name(..)` call text of an operand that is one call of the bare owner
/// `name`, spelled bare or through a path (`krate::name(..)`). `None` when
/// anything but path segments precedes the name (a receiver, a wrapping
/// call, a reference, a parenthesis), so the caller reads the arguments of
/// the owner call and of nothing else.
pub(super) fn bare_owner_call<'a>(operand: &'a str, name: &str) -> Option<&'a str> {
    let operand = operand.trim();
    let open = operand.find('(')?;
    let path = operand.get(..open)?.trim_end();
    let qualifier = path.strip_suffix(name)?;
    let path_only = qualifier.is_empty()
        || (qualifier.ends_with("::")
            && qualifier
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == ':'));
    operand.get(qualifier.len()..).filter(|_| path_only)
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
