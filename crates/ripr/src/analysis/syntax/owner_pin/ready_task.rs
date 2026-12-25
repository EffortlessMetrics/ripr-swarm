//! `assert_eq!(assert_ready!(task.poll()), false)` beside
//! `let mut task = tokio_test::task::spawn(owner(10));` (#20595).
//!
//! An assertion with a nested macro is refused, because the macro may hide an
//! exit. `assert_ready!` hides none, yet the comparison around it can still be
//! one that no change of the owner reaches (`assert_ready!(..) as u8 / 2`, a
//! future that wraps the owner). Only the plain shape is admitted here: the
//! whole operand is the polled task, the task is the owner's own future, and
//! the other operand is a constant. Every other shape stays refused.

use super::{ast, imports_only_from, unraw};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::ast::HasArgList;
use ra_ap_syntax::{AstNode, SyntaxNode};

/// Whether the operands in `tree`, those of `assert!`, `assert_eq!` or
/// `assert_ne!`, compare one ready task with a constant.
pub(super) fn compares_ready_task(tree: &ast::TokenTree) -> bool {
    compared_task(tree).is_some()
}

fn compared_task(tree: &ast::TokenTree) -> Option<()> {
    let call = tree.syntax().parent().and_then(ast::MacroCall::cast)?;
    let test = call.syntax().ancestors().find_map(ast::Fn::cast)?;
    let file = call.syntax().ancestors().last()?;
    let compared = match call.path()?.segment()?.name_ref()?.text().as_ref() {
        "assert" => 1,
        "assert_eq" | "assert_ne" => 2,
        _ => return None,
    };
    let text = tree.syntax().text().to_string();
    let inner = text.get(1..text.len().checked_sub(1)?)?;
    let parsed = parse_clean_source_file(&format!(
        "fn operands() {{ let _ = ({}, ()); }}",
        inner.trim_end().trim_end_matches(',')
    ))?;
    let operands: Vec<ast::Expr> = parsed
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::TupleExpr::cast)?
        .fields()
        .collect();
    let nested = operands
        .iter()
        .flat_map(|operand| operand.syntax().descendants())
        .filter(|node| ast::MacroCall::can_cast(node.kind()))
        .count();
    if nested != 1 || operands.len() <= compared {
        return None;
    }
    let mut task = None;
    for operand in &operands[..compared] {
        match polled_task(operand) {
            Some(name) => task = Some(name),
            None if is_constant(operand.syntax()) => {}
            None => return None,
        }
    }
    spawns_one_call(&test, &file, &task?).then_some(())
}

/// The local `task` of `assert_ready!(task.poll())`, or of its negation.
fn polled_task(operand: &ast::Expr) -> Option<String> {
    let operand = match operand {
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Not) => {
            prefix.expr()?
        }
        other => other.clone(),
    };
    let ast::Expr::MacroExpr(call) = operand else {
        return None;
    };
    let polled: String = call
        .macro_call()?
        .token_tree()?
        .syntax()
        .text()
        .to_string()
        .split_whitespace()
        .collect();
    let (name, rest) = polled.strip_prefix('(')?.split_once(".poll()")?;
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    (plain && (rest.starts_with(',') || rest == ")")).then(|| name.to_string())
}

/// Whether `node` reads no local and calls nothing but a constructor.
fn is_constant(node: &SyntaxNode) -> bool {
    node.descendants().all(|node| {
        !ast::MethodCallExpr::can_cast(node.kind())
            && !ast::BlockExpr::can_cast(node.kind())
            && ast::PathExpr::cast(node).is_none_or(|path| {
                path.path()
                    .and_then(|path| path.segment()?.name_ref())
                    .is_some_and(|name| name.text().starts_with(|c: char| c.is_ascii_uppercase()))
            })
    })
}

/// Whether `test` binds `task` once, to `tokio_test::task::spawn(f(..))`.
fn spawns_one_call(test: &ast::Fn, file: &SyntaxNode, task: &str) -> bool {
    let mut bound = test
        .syntax()
        .descendants()
        .filter_map(ast::Name::cast)
        .filter(|name| unraw(name.text()) == task);
    let (Some(name), None) = (bound.next(), bound.next()) else {
        return false;
    };
    let spawned = || {
        let pattern = name.syntax().parent().and_then(ast::IdentPat::cast)?;
        let binding = pattern.syntax().parent().and_then(ast::LetStmt::cast)?;
        let ast::Expr::CallExpr(spawn) = binding.initializer()? else {
            return None;
        };
        let callee = spawn.expr()?.syntax().text().to_string();
        let from_crate = match callee.trim_start_matches("::") {
            "tokio_test::task::spawn" => true,
            "task::spawn" => imports_only_from(file, "tokio_test", "task"),
            _ => false,
        };
        let mut handed = spawn.arg_list()?.args();
        let (Some(ast::Expr::CallExpr(future)), None) = (handed.next(), handed.next()) else {
            return None;
        };
        // `wrap(owner(10))` hands over another function's future.
        let plain = matches!(future.expr()?, ast::Expr::PathExpr(_))
            && future.arg_list()?.syntax().descendants().all(|node| {
                !ast::CallExpr::can_cast(node.kind())
                    && !ast::MethodCallExpr::can_cast(node.kind())
                    && !ast::MacroCall::can_cast(node.kind())
                    && !ast::BlockExpr::can_cast(node.kind())
            });
        (from_crate && plain).then_some(())
    };
    spawned().is_some()
}
