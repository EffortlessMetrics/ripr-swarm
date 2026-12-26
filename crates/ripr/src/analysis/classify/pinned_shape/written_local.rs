//! The statements that change a local the owner then returns: an expression
//! run for its effect, and a `write!` into the local (#20889).

use ra_ap_syntax::{AstNode, ast};

/// The expression a statement runs for its effect: an expression statement,
/// or the initializer of `let _ = ..;`.
pub(super) fn changed_effect(statement: &ast::Stmt) -> Option<ast::Expr> {
    match statement {
        ast::Stmt::ExprStmt(expr) => expr.expr(),
        ast::Stmt::LetStmt(let_stmt) => matches!(let_stmt.pat(), Some(ast::Pat::WildcardPat(_)))
            .then(|| let_stmt.initializer())?,
        ast::Stmt::Item(_) => None,
    }
}

/// #20889: the local a `write!(local, ..)` or `writeln!(local, ..)` writes
/// into, read through a trailing `.unwrap()` or `.expect(..)`.
pub(super) fn write_destination(expr: &ast::Expr) -> Option<String> {
    let call = match expr {
        ast::Expr::MacroExpr(expr) => expr.macro_call()?,
        ast::Expr::MethodCallExpr(outer)
            if matches!(outer.name_ref()?.text().trim(), "unwrap" | "expect") =>
        {
            let ast::Expr::MacroExpr(inner) = outer.receiver()? else {
                return None;
            };
            inner.macro_call()?
        }
        _ => return None,
    };
    let name = call.path()?.segment()?.name_ref()?.text().to_string();
    if !matches!(name.as_str(), "write" | "writeln") {
        return None;
    }
    let tokens = call.token_tree()?.syntax().text().to_string();
    let first = tokens.get(1..)?.split([',', ')']).next()?.trim();
    let first = first.strip_prefix("&mut ").unwrap_or(first).trim();
    (!first.is_empty()
        && first
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
    .then(|| first.to_string())
}
