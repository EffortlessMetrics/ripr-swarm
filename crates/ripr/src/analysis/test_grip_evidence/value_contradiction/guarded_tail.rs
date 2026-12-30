//! #20528: read a shared constructor tail below early-return guards.
//!
//! ```text
//! fn bump(n: i32) -> Option<i32> {
//!     if n > 100 { return None; }
//!     Some(n * 2)          // changed to Some(n * 3)
//! }
//! ```
//!
//! The constructor peel (#15414) reads only an owner whose whole body is the
//! one constructor, so a guard above the tail left the two versions
//! uncompared and a pin at `bump(0)` kept its credit although `Some(0)` is
//! the value on both versions.
//!
//! The guards are the same text in both versions. At any call, either one
//! guard returns, and both versions return that same value, or none does,
//! and both reach the tail. So equal tail payloads at a call mean equal
//! owner values there whatever the guards decide. That is agreement-only
//! evidence: different payloads say nothing, because a guard may return
//! first. Every caller of the peel uses it to withhold credit, never to
//! grant it.

use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{AstNode, SyntaxKind, ast, ast::HasName};

/// Both owner texts with their leading guards dropped, or `None` when either
/// is not one or more `if <condition> { return <value>; }` statements above
/// a tail expression, or when the guards differ between the versions.
///
/// A `mut` anywhere in the parameter list refuses: a condition could then
/// change a value the tail reads. A condition holding a macro, closure,
/// block, assignment, `let` or `.await` refuses for the same reason.
pub(super) fn without_shared_guards(current: &str, baseline: &str) -> Option<(String, String)> {
    let (current_guards, current_tail) = split_guards(current)?;
    let (baseline_guards, baseline_tail) = split_guards(baseline)?;
    (current_guards == baseline_guards).then_some((current_tail, baseline_tail))
}

/// The guard statements' texts, and the function rebuilt without them.
fn split_guards(body: &str) -> Option<(Vec<String>, String)> {
    let parse = parse_clean_source_file(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let param_list = function.param_list()?;
    if param_list
        .syntax()
        .descendants_with_tokens()
        .any(|element| element.kind() == SyntaxKind::MUT_KW)
    {
        return None;
    }
    let statements = function.body()?.stmt_list()?;
    let tail = statements.tail_expr()?;
    let mut guards = Vec::new();
    for statement in statements.statements() {
        let ast::Stmt::ExprStmt(statement) = statement else {
            return None;
        };
        let ast::Expr::IfExpr(guard) = statement.expr()? else {
            return None;
        };
        if guard.else_branch().is_some() || !is_plain_condition(&guard.condition()?) {
            return None;
        }
        let then = guard.then_branch()?.stmt_list()?;
        let returned = match (then.statements().next(), then.tail_expr()) {
            (None, Some(ast::Expr::ReturnExpr(returned))) => returned,
            (Some(ast::Stmt::ExprStmt(only)), None) if then.statements().count() == 1 => {
                match only.expr()? {
                    ast::Expr::ReturnExpr(returned) => returned,
                    _ => return None,
                }
            }
            _ => return None,
        };
        returned.expr()?;
        guards.push(guard.syntax().text().to_string());
    }
    if guards.is_empty() {
        return None;
    }
    let return_type = function
        .ret_type()
        .map(|ret| format!(" {}", ret.syntax().text()))
        .unwrap_or_default();
    Some((
        guards,
        format!(
            "fn {}{}{} {{\n    {}\n}}\n",
            function.name()?.text(),
            param_list.syntax().text(),
            return_type,
            tail.syntax().text()
        ),
    ))
}

/// Whether evaluating `condition` can change nothing the tail reads.
fn is_plain_condition(condition: &ast::Expr) -> bool {
    condition.syntax().descendants().all(|node| {
        let assigns = ast::BinExpr::cast(node.clone())
            .and_then(|binary| binary.op_kind())
            .is_some_and(|op| matches!(op, ast::BinaryOp::Assignment { .. }));
        !assigns
            && !matches!(
                node.kind(),
                SyntaxKind::MACRO_EXPR
                    | SyntaxKind::MACRO_CALL
                    | SyntaxKind::CLOSURE_EXPR
                    | SyntaxKind::BLOCK_EXPR
                    | SyntaxKind::LET_EXPR
                    | SyntaxKind::AWAIT_EXPR
            )
    }) && !condition
        .syntax()
        .descendants_with_tokens()
        .any(|element| element.kind() == SyntaxKind::MUT_KW)
}
