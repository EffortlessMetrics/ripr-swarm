//! Whether a function can only return a literal (#10302), so a comparison on
//! its returned value cannot observe any call made inside it.

use super::parse_clean_source_file;
use ra_ap_syntax::{AstNode, SyntaxKind, ast};

/// `true` when `fn_text` declares one function whose every exit yields the
/// same kind of value: a literal tail expression (optionally negated or
/// parenthesised), with no `return`, `?`, macro or closure that could leave
/// with something else. `false` for anything else, including text that does
/// not parse; callers keep their conservative reading then.
pub(crate) fn returns_only_a_literal(fn_text: &str) -> bool {
    let Some(parse) = parse_clean_source_file(fn_text) else {
        return false;
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return false;
    };
    let Some(body) = function.body() else {
        return false;
    };
    let can_leave_early = body.syntax().descendants().any(|node| {
        matches!(
            node.kind(),
            SyntaxKind::RETURN_EXPR
                | SyntaxKind::TRY_EXPR
                | SyntaxKind::MACRO_CALL
                | SyntaxKind::CLOSURE_EXPR
                | SyntaxKind::BECOME_EXPR
        )
    });
    !can_leave_early && body.tail_expr().is_some_and(|tail| is_literal(&tail))
}

fn is_literal(expr: &ast::Expr) -> bool {
    match expr {
        ast::Expr::Literal(_) => true,
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|inner| is_literal(&inner)),
        ast::Expr::PrefixExpr(prefix) => {
            prefix.op_kind() == Some(ast::UnaryOp::Neg)
                && prefix.expr().is_some_and(|inner| is_literal(&inner))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
