//! Awaited `async fn` test helper shape (#20539).
//!
//! ```text
//! async fn check(qty: u32, expected: bool) {
//!     assert_eq!(over(qty).await, expected);
//! }
//! #[tokio::test] async fn boundary() { check(10, false).await; }
//! ```
//!
//! Calling an `async fn` only builds its future, so the helper-credit pass
//! refuses every `async` helper: its assertion may never run. It does run
//! when the test polls that future to completion on the spot. This module
//! answers that one question from the two bodies, and answers `false` for
//! every shape it cannot read.

use super::*;

/// Whether every mention of `helper` in `test_text` is a direct call that is
/// the operand of `.await`, in code the test itself runs, and `helper_text`
/// defers no other code.
///
/// `false` when either text does not parse cleanly; when the helper holds a
/// closure or an `async` block (their assertions wait on a second poll or
/// call); when the test names the helper anywhere else, a macro argument
/// included (`tokio::spawn(check(..))`, `let f = check(..)`,
/// `join!(check(..))`); and when an awaited call sits in a closure, an
/// `async` block or a nested `fn`, which the test may never run.
///
/// Pure in the three texts, and asked again by the credit pass of every index
/// a run builds, so the run memo keeps it (#8629).
pub(crate) fn awaited_wherever_named(test_text: &str, helper_text: &str, helper: &str) -> bool {
    crate::analysis::syntax::run_memo::memoize_with(
        crate::analysis::syntax::run_memo::Product::AwaitedHelper,
        0,
        &format!("{helper}\0{helper_text}"),
        test_text,
        || awaited_wherever_named_uncached(test_text, helper_text, helper),
    )
}

fn awaited_wherever_named_uncached(test_text: &str, helper_text: &str, helper: &str) -> bool {
    let (Some(test), Some(body)) = (
        parse_clean_source_file(test_text),
        parse_clean_source_file(helper_text),
    ) else {
        return false;
    };
    if body.tree().syntax().descendants().any(defers_code) {
        return false;
    }
    let Some(function) = test
        .tree()
        .syntax()
        .descendants()
        .find(|node| ast::Fn::can_cast(node.kind()))
    else {
        return false;
    };
    every_mention_awaited(&function, helper)
}

/// Whether `helper`, an `async fn`, holds a closure or an `async` block,
/// whose code a single poll to completion of the helper may never run.
pub(crate) fn helper_defers_code(helper: &ast::Fn) -> bool {
    helper.syntax().descendants().any(defers_code)
}

/// The test-side half of [`awaited_wherever_named`] over the parsed `test`
/// function: it names `helper` at least once, and only as the unqualified
/// callee of a call awaited at once in the test's own code.
pub(crate) fn every_mention_awaited(test: &SyntaxNode, helper: &str) -> bool {
    let mut mentions = 0usize;
    for token in test
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == helper)
    {
        mentions += 1;
        if !awaited_direct_call(&token, test) {
            return false;
        }
    }
    mentions > 0
}

fn defers_code(node: SyntaxNode) -> bool {
    ast::ClosureExpr::can_cast(node.kind())
        || ast::BlockExpr::cast(node).is_some_and(|block| block.async_token().is_some())
}

/// `token` is the unqualified callee of a call whose value is awaited at
/// once, with no closure, `async` block or nested `fn` between it and `test`.
fn awaited_direct_call(token: &ra_ap_syntax::SyntaxToken, test: &SyntaxNode) -> bool {
    let Some(path) = token
        .parent()
        .and_then(ast::NameRef::cast)
        .and_then(|name| name.syntax().parent())
        .and_then(ast::PathSegment::cast)
        .filter(|segment| segment.generic_arg_list().is_none())
        .and_then(|segment| segment.syntax().parent())
        .and_then(ast::Path::cast)
        .filter(|path| path.qualifier().is_none())
        .and_then(|path| path.syntax().parent())
        .and_then(ast::PathExpr::cast)
    else {
        return false;
    };
    let Some(call) = path.syntax().parent().and_then(ast::CallExpr::cast) else {
        return false;
    };
    if call.expr().map(|callee| callee.syntax().clone()) != Some(path.syntax().clone()) {
        return false;
    }
    let Some(awaited) = call.syntax().parent().and_then(ast::AwaitExpr::cast) else {
        return false;
    };
    for ancestor in awaited.syntax().ancestors() {
        if &ancestor == test {
            return true;
        }
        if ast::Fn::can_cast(ancestor.kind()) || defers_code(ancestor) {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests;
