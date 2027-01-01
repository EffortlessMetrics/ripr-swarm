//! A test's own `if <check> { panic!(..) }` on one call's boolean result
//! (#20216): `if !gate(100) { panic!("closed at 100"); }`.
//!
//! The guard fails the test exactly when the call returns the refused
//! boolean, as `assert!(gate(100))` does. This only names the guard and its
//! call. Whether the guard runs, and whether `panic!` is the standard macro,
//! is the shared assertion admission's answer for the guard's key; what the
//! call means is the classifier's.

use super::{DIVERGING_MACROS, err_return_guard_key};
use ra_ap_syntax::ast::{self, AstNode, HasArgList, HasAttrs};
use ra_ap_syntax::{NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken};

/// One such guard, admitted by its test's own scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PanicGuard {
    /// The line of the guard's `if`.
    pub(crate) line: usize,
    /// The guard's admission key: never the text of an assertion or of an
    /// Err-return guard.
    pub(crate) key: String,
    /// The called path as written (`gate`, `app::gate`).
    pub(crate) path: String,
    /// The whole call as written.
    pub(crate) call: String,
}

/// The guard `guard` spells, or `None` for any other `if`: one with an
/// `else`, an attribute, a body that is not exactly one `panic!`-family
/// invocation whose arguments only format values, or a condition that is not
/// one whole path call, plain, negated or compared with a boolean literal.
pub(super) fn panic_guard(guard: &ast::IfExpr, line: usize) -> Option<PanicGuard> {
    if guard.else_branch().is_some()
        || guard
            .syntax()
            .descendants()
            .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    let body = guard.then_branch()?;
    if body.modifier().is_some() || body.label().is_some() {
        return None;
    }
    let body = body.stmt_list()?;
    let mut statements = body.statements();
    let only = match (statements.next(), statements.next(), body.tail_expr()) {
        (Some(ast::Stmt::ExprStmt(statement)), None, None) => statement.expr()?,
        (None, None, Some(tail)) => tail,
        _ => return None,
    };
    let ast::Expr::MacroExpr(invocation) = only else {
        return None;
    };
    let invocation = invocation.macro_call()?;
    let name = invocation.path()?.syntax().text().to_string();
    if !DIVERGING_MACROS.contains(&name.as_str()) {
        return None;
    }
    let condition = guard.condition()?;
    let call = tested_call(&condition)?;
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    if !formats_values(&invocation, &call) {
        return None;
    }
    Some(PanicGuard {
        line,
        key: format!(
            "panic {}",
            err_return_guard_key(&condition.syntax().text().to_string())
        ),
        path: callee.path()?.syntax().text().to_string(),
        call: call.syntax().text().to_string(),
    })
}

/// The one call whose boolean result `condition` is, or is the negation of:
/// `f(..)`, `!f(..)`, `f(..) == false`, `true != f(..)`.
fn tested_call(condition: &ast::Expr) -> Option<ast::CallExpr> {
    match condition {
        ast::Expr::CallExpr(call) => call.attrs().next().is_none().then(|| call.clone()),
        ast::Expr::ParenExpr(inner) => tested_call(&inner.expr()?),
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Not) => {
            tested_call(&prefix.expr()?)
        }
        ast::Expr::BinExpr(comparison)
            if matches!(
                comparison.op_kind(),
                Some(ast::BinaryOp::CmpOp(ast::CmpOp::Eq { .. }))
            ) =>
        {
            let (left, right) = (comparison.lhs()?, comparison.rhs()?);
            match (is_boolean(&left), is_boolean(&right)) {
                (false, true) => tested_call(&left),
                (true, false) => tested_call(&right),
                _ => None,
            }
        }
        _ => None,
    }
}

fn is_boolean(expression: &ast::Expr) -> bool {
    matches!(expression, ast::Expr::Literal(literal)
        if matches!(literal.kind(), ast::LiteralKind::Bool(_)))
}

/// Whether the panic's arguments hold no bracketed group but the tested
/// call's own arguments (`panic!("thr(100) was {}", thr(100))`). They run
/// before the panic, so any other call, block or macro there may leave the
/// test first (`panic!("{:?}", std::process::exit(0))`).
fn formats_values(invocation: &ast::MacroCall, call: &ast::CallExpr) -> bool {
    let Some(arguments) = invocation.token_tree() else {
        return false;
    };
    let tested = call.expr().zip(call.arg_list());
    arguments
        .syntax()
        .children()
        .filter_map(ast::TokenTree::cast)
        .all(|group| {
            tested.as_ref().is_some_and(|(callee, list)| {
                group.syntax().text() == list.syntax().text()
                    && called_path(group.syntax()) == callee.syntax().text().to_string()
            })
        })
}

/// The plain path written right before `group` in a token tree.
fn called_path(group: &SyntaxNode) -> String {
    let part = |token: &SyntaxToken| {
        matches!(token.kind(), SyntaxKind::COLON | SyntaxKind::COLON2)
            || token.kind() == SyntaxKind::IDENT
            || token.kind().is_keyword(ra_ap_syntax::Edition::Edition2024)
    };
    let mut parts = Vec::new();
    let mut previous = group.prev_sibling_or_token();
    while let Some(NodeOrToken::Token(token)) = previous {
        if token.kind().is_trivia() {
            previous = token.prev_sibling_or_token();
            continue;
        }
        if !part(&token) {
            break;
        }
        previous = token.prev_sibling_or_token();
        parts.push(token.text().to_string());
    }
    parts.reverse();
    parts.concat()
}

#[cfg(test)]
mod tests;
