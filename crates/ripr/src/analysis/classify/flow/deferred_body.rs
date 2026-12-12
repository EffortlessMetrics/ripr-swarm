//! #18694: an error value built inside a closure or `async` block is that
//! body's value, not the owner's. The owner may never run the body (an
//! uncalled `let _f = || ..`, a dropped `async { .. }`), and when it does the
//! value leaves through the body's caller, not through the owner's own exits.
//! An exact pin on the owner's result therefore cannot credit the changed
//! line merely because another owner exit builds the same variant.
//!
//! The scope is read from the bounded parser: the innermost function-like
//! node (`fn`, closure, `async` block) that covers the changed error
//! construction decides. A nested `fn` is a separate item that other rules
//! already read; only a closure or `async` block that is not a call argument
//! answers `true` here (see the end of the function). An
//! owner body the parser refuses, or a line outside it, answers `false` and
//! keeps the existing reading.

use super::super::super::rust_index::FunctionSummary;
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::Probe;
use ra_ap_syntax::{AstNode, TextSize, ast};

/// Whether the error construction on the probe line sits inside a closure or
/// `async` block of the owner rather than directly in the owner's body.
pub(super) fn error_built_in_closure_or_async_block(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
) -> bool {
    let Some(owner) = owner_fn else {
        return false;
    };
    let Some(offset) = probe.location.line.checked_sub(owner.start_line) else {
        return false;
    };
    let line_start = if offset == 0 {
        0
    } else {
        match owner.body.match_indices('\n').nth(offset - 1) {
            Some((position, _)) => position + 1,
            None => return false,
        }
    };
    let line = owner.body[line_start..]
        .split('\n')
        .next()
        .unwrap_or_default();
    // Anchor on the `Err` construction (`let f = || Err(..)` starts in the
    // owner but builds the value in the closure), then on the changed
    // expression (a diff probe may carry only `E::X` of `.map_err(|_| E::X)`);
    // a payload line of a split `return Err(\n ..\n)` anchors on its first
    // character.
    let expression = probe.expression.trim();
    let anchor = line
        .find("Err(")
        .or_else(|| line.find("Err::<"))
        .or_else(|| {
            (!expression.is_empty())
                .then(|| line.find(expression))
                .flatten()
        })
        .or_else(|| line.find(|ch: char| !ch.is_whitespace()));
    let Some(anchor) = anchor else {
        return false;
    };
    let Ok(anchor) = u32::try_from(line_start + anchor).map(TextSize::from) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(&owner.body) else {
        return false;
    };
    let Some(scope) = parse
        .tree()
        .syntax()
        .token_at_offset(anchor)
        .right_biased()
        .into_iter()
        .flat_map(|token| token.parent_ancestors())
        .find(|node| {
            ast::Fn::can_cast(node.kind())
                || ast::ClosureExpr::can_cast(node.kind())
                || ast::BlockExpr::cast(node.clone())
                    .is_some_and(|block| block.async_token().is_some())
        })
    else {
        return false;
    };
    if ast::Fn::can_cast(scope.kind()) {
        return false;
    }
    // A closure or `async` block handed straight to a call (`.map_err(|_|
    // E::X)?`, `.ok_or_else(|| ..)`, `spawn(async { .. })`) is run by that
    // call, and an adaptor's value commonly becomes the owner's error
    // through `?`. Which calls run their argument is not resolved here, so
    // those keep the existing reading; only a body bound or left on its own
    // (`let _f = || ..`, `let fut = async { .. }`) is withheld.
    !scope
        .parent()
        .is_some_and(|parent| ast::ArgList::can_cast(parent.kind()))
}
