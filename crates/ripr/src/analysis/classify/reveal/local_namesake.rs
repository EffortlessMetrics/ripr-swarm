//! #21628: a call of a function that the test declares itself.
//!
//! `fn refund(_: i64) -> Result<i64, E> { Err(E::Limit) }` inside a test body
//! shadows the changed `refund`, so `assert!(matches!(refund(9),
//! Err(E::Limit)))` runs the test's own function. The error variant it shares
//! with the changed line credited it all the same.
//!
//! This only narrows credit. A declaration in an inner block, one after the
//! assertion, one that may hand the call on to the changed function, or a call
//! that is spelled with a path keeps the reading as it was.

use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::TestSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode};

/// Whether every mention of `owner` in `assertion`, an assertion of `test`,
/// is a bare call of a function or a closure that the test body declares.
pub(super) fn calls_a_local_namesake(test: &TestSummary, assertion: &str, owner: &str) -> bool {
    let declared = test.nested_fn_names.iter().any(|name| name == owner)
        || test
            .let_bindings
            .iter()
            .any(|binding| binding.name == owner);
    if !declared || !only_calls_bare(assertion, owner) {
        return false;
    }
    let body = test.body.as_str();
    let Some(parse) = parse_clean_source_file_memoized(body) else {
        return false;
    };
    let Some(statements) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
        .and_then(|function| function.body()?.stmt_list())
    else {
        return false;
    };
    let assertion = assertion.trim().trim_end_matches(';');
    let mut spelled = body.match_indices(assertion).map(|(at, _)| at).peekable();
    if spelled.peek().is_none() {
        return false;
    }
    // A function item is in scope in the whole block, a `let` from its end.
    let from = statements
        .statements()
        .find_map(|statement| match statement {
            ast::Stmt::Item(ast::Item::Fn(function)) => (is_named(&function, owner)
                && function.attrs().next().is_none()
                && calls_nothing(function.body()?.syntax()))
            .then_some(0),
            ast::Stmt::LetStmt(statement) => {
                let ast::Pat::IdentPat(name) = statement.pat()? else {
                    return None;
                };
                let ast::Expr::ClosureExpr(closure) = statement.initializer()? else {
                    return None;
                };
                (is_named(&name, owner)
                    && statement.attrs().next().is_none()
                    && calls_nothing(closure.body()?.syntax()))
                .then(|| usize::from(statement.syntax().text_range().end()))
            }
            _ => None,
        });
    from.is_some_and(|from| spelled.all(|at| at >= from))
}

fn is_named(item: &impl HasName, name: &str) -> bool {
    item.name().is_some_and(|declared| declared.text() == name)
}

/// Whether nothing in `body` could run the changed function: no macro, no
/// method, and no call but one of a constructor (`Err(..)`, `E::Code(..)`).
fn calls_nothing(body: &SyntaxNode) -> bool {
    body.descendants().all(|node| {
        if let Some(call) = ast::CallExpr::cast(node.clone()) {
            return matches!(call.expr(), Some(ast::Expr::PathExpr(path)) if path
                .path()
                .and_then(|path| path.segment()?.name_ref())
                .is_some_and(|name| name.text().starts_with(char::is_uppercase)));
        }
        !ast::MethodCallExpr::can_cast(node.kind()) && !ast::MacroCall::can_cast(node.kind())
    })
}

/// Whether `text` has `name`, and only as `name(`.
fn only_calls_bare(text: &str, name: &str) -> bool {
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let masked = mask_comments_and_strings(text);
    let mut mentions = masked
        .match_indices(name)
        .filter(|(at, _)| {
            !masked[..*at].ends_with(word) && !masked[at + name.len()..].starts_with(word)
        })
        .peekable();
    mentions.peek().is_some()
        && mentions.all(|(at, _)| {
            let before = masked[..at].trim_end();
            !before.ends_with("::")
                && !before.ends_with('.')
                && masked[at + name.len()..].trim_start().starts_with('(')
        })
}
