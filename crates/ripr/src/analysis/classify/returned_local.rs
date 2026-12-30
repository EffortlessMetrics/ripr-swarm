//! An `if` that sets a local which the function returns (#21472).
//!
//! `let mut out = "low"; if n > 5 { out = "high"; } out` returns another value
//! whenever the branch is taken, as the tail `if n > 5 { "high" } else
//! { "low" }` does. The condition therefore reaches the return value.
//!
//! Read only when the branch always changes the result: it replaces one
//! literal by a different one, adds a nonzero integer literal, or appends to a
//! list or string that the function builds. `if n > 50 { out = 50; }` is not
//! read, since the value may be 50 already.

use crate::analysis::facts::FunctionSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::domain::Probe;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{ArithOp, BinaryOp, HasArgList, HasName},
};

/// Whether the changed condition of `probe` decides a branch that always
/// changes the local which `owner` returns.
pub(in crate::analysis) fn changes_the_returned_local(
    owner: &FunctionSummary,
    probe: &Probe,
) -> bool {
    local_changed_under(&owner.body, &probe.expression).is_some()
}

/// The returned local that the branch under `condition` changes in `function`.
pub(super) fn local_changed_under(function: &str, condition: &str) -> Option<String> {
    let parse = parse_clean_source_file_memoized(function)?;
    let owner = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let body = owner.body()?.stmt_list()?;
    let local = plain_name(&body.tail_expr()?)?;
    // `Saturating<i32>` takes `+= 5` too, and may keep its value.
    let number = owner
        .ret_type()
        .and_then(|returned| returned.ty())
        .is_some_and(|returned| is_primitive_integer(&returned.syntax().text().to_string()));
    let statements = body.statements().collect::<Vec<_>>();
    let own_condition = |branch: &ast::IfExpr| {
        branch
            .condition()
            .is_some_and(|own| own.syntax().text() == condition.trim())
    };
    let mut found = statements.iter().enumerate().filter(|(_, statement)| {
        statement
            .syntax()
            .descendants()
            .filter_map(ast::IfExpr::cast)
            .any(|branch| own_condition(&branch))
    });
    let (Some((at, statement)), None) = (found.next(), found.next()) else {
        return None;
    };
    let (before, after) = (statements.get(..at)?, statements.get(at + 1..)?);
    let changes = match statement {
        ast::Stmt::LetStmt(binding) => {
            let ast::Expr::IfExpr(branch) = binding.initializer()? else {
                return None;
            };
            own_condition(&branch)
                && binds(binding, &local)
                && after.is_empty()
                && matches!(
                    (sole_value(branch.then_branch()), else_value(&branch)),
                    (Some(taken), Some(other)) if literals_differ(&taken, &other)
                )
        }
        ast::Stmt::ExprStmt(statement) => {
            let ast::Expr::IfExpr(branch) = statement.expr()? else {
                return None;
            };
            let start = before.iter().rposition(
                |statement| matches!(statement, ast::Stmt::LetStmt(binding) if binds(binding, &local)),
            )?;
            let ast::Stmt::LetStmt(binding) = before.get(start)? else {
                return None;
            };
            let start_value = binding.initializer()?;
            let between = before.get(start + 1..)?;
            let rebound = between.iter().any(|other| {
                matches!(other, ast::Stmt::LetStmt(other)
                    if other.pat().is_some_and(|pattern| names(pattern.syntax(), &local)))
            });
            if rebound {
                return None;
            }
            let write = sole_statement(&branch)?;
            own_condition(&branch)
                && branch.else_branch().is_none()
                && !names(branch.condition()?.syntax(), &local)
                && if adds_to(&write, &local, &start_value, number) {
                    after
                        .iter()
                        .all(|later| adds_or_ignores(later, &local, &start_value, number))
                } else {
                    let untouched = between
                        .iter()
                        .chain(after)
                        .all(|other| !names(other.syntax(), &local));
                    untouched
                        && !after.iter().any(may_leave)
                        && assigned(&write, &local)
                            .is_some_and(|value| literals_differ(&value, &start_value))
                }
        }
        ast::Stmt::Item(_) => false,
    };
    changes.then_some(local)
}

fn is_primitive_integer(name: &str) -> bool {
    [
        "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
    ]
    .contains(&name)
}

fn plain_name(expression: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = expression else {
        return None;
    };
    Some(path.path()?.as_single_name_ref()?.text().to_string())
}

fn binds(binding: &ast::LetStmt, local: &str) -> bool {
    matches!(binding.pat(), Some(ast::Pat::IdentPat(pattern))
        if pattern.name().is_some_and(|name| name.text() == local))
}

/// Whether `node` spells `local` anywhere, a macro's tokens included.
fn names(node: &SyntaxNode, local: &str) -> bool {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| token.text() == local || token.text().contains(&format!("{{{local}")))
}

/// The one expression in a block that holds nothing else.
fn sole_value(block: Option<ast::BlockExpr>) -> Option<ast::Expr> {
    let list = block?.stmt_list()?;
    let tail = list.tail_expr()?;
    list.statements().next().is_none().then_some(tail)
}

fn else_value(branch: &ast::IfExpr) -> Option<ast::Expr> {
    match branch.else_branch()? {
        ast::ElseBranch::Block(block) => sole_value(Some(block)),
        ast::ElseBranch::IfExpr(_) => None,
    }
}

/// The one statement of the branch, `out = 2;` or `out.push(n);`.
fn sole_statement(branch: &ast::IfExpr) -> Option<ast::Expr> {
    let list = branch.then_branch()?.stmt_list()?;
    let mut statements = list.statements();
    match (statements.next(), statements.next(), list.tail_expr()) {
        (Some(ast::Stmt::ExprStmt(only)), None, None) => only.expr(),
        (None, None, tail) => tail,
        _ => None,
    }
}

/// The value in `local = value`.
fn assigned(write: &ast::Expr, local: &str) -> Option<ast::Expr> {
    let ast::Expr::BinExpr(assignment) = write else {
        return None;
    };
    let plain = matches!(assignment.op_kind()?, BinaryOp::Assignment { op: None });
    let own = plain_name(&assignment.lhs()?).is_some_and(|name| name == local);
    (plain && own).then(|| assignment.rhs()).flatten()
}

/// Whether `write` always leaves more, or another number, in `local`, which
/// started as `start`. `number` says whether it is a primitive integer.
fn adds_to(write: &ast::Expr, local: &str, start: &ast::Expr, number: bool) -> bool {
    let is_local = |expression: Option<ast::Expr>| {
        expression.and_then(|own| plain_name(&own)).as_deref() == Some(local)
    };
    match write {
        ast::Expr::BinExpr(assignment) => {
            let steps = matches!(
                assignment.op_kind(),
                Some(BinaryOp::Assignment {
                    op: Some(ArithOp::Add | ArithOp::Sub)
                })
            );
            steps
                && number
                && is_local(assignment.lhs())
                && matches!(
                    assignment.rhs().as_ref().and_then(literal),
                    Some(Literal::Integer(step)) if step != 0
                )
        }
        ast::Expr::MethodCallExpr(call) => {
            let method = call.name_ref().map(|name| name.text().to_string());
            let argument = call.arg_list().and_then(|list| list.args().next());
            let grows = match method.as_deref() {
                Some("push") => true,
                Some("push_str") => matches!(
                    argument.as_ref().and_then(literal),
                    Some(Literal::Text(text)) if !text.is_empty()
                ),
                _ => false,
            };
            grows
                && is_local(call.receiver())
                && builds_list_or_string(start)
                && !argument.is_some_and(|argument| names(argument.syntax(), local))
        }
        _ => false,
    }
}

/// Whether `statement` can return before the tail is reached.
fn may_leave(statement: &ast::Stmt) -> bool {
    statement
        .syntax()
        .descendants()
        .any(|node| ast::ReturnExpr::can_cast(node.kind()) || ast::TryExpr::can_cast(node.kind()))
}

/// Whether `later`, a statement after the branch, runs alike on both versions
/// and only adds to `local`.
fn adds_or_ignores(later: &ast::Stmt, local: &str, start: &ast::Expr, number: bool) -> bool {
    if !names(later.syntax(), local) {
        return !may_leave(later);
    }
    let ast::Stmt::ExprStmt(statement) = later else {
        return false;
    };
    match statement.expr() {
        // A step back could undo the branch only in the same way on both
        // versions, since the condition does not read the local.
        Some(ast::Expr::IfExpr(branch)) => {
            branch.else_branch().is_none()
                && branch
                    .condition()
                    .is_some_and(|condition| !names(condition.syntax(), local))
                && sole_statement(&branch)
                    .is_some_and(|write| adds_to(&write, local, start, number))
        }
        Some(write) => adds_to(&write, local, start, number),
        None => false,
    }
}

/// `Vec::new()`, `vec![..]`, `String::from(..)`, `"..".to_string()` and the
/// like, whose `push` keeps every element.
fn builds_list_or_string(value: &ast::Expr) -> bool {
    match value {
        ast::Expr::MacroExpr(call) => {
            call.macro_call()
                .and_then(|call| call.path())
                .is_some_and(|path| {
                    ["vec", "format"].contains(&path.syntax().text().to_string().as_str())
                })
        }
        ast::Expr::CallExpr(call) => call.expr().is_some_and(|callee| {
            let callee = callee.syntax().text().to_string();
            [
                "Vec::new",
                "Vec::from",
                "Vec::with_capacity",
                "String::new",
                "String::from",
                "String::with_capacity",
            ]
            .contains(&callee.as_str())
        }),
        ast::Expr::MethodCallExpr(call) => call
            .name_ref()
            .is_some_and(|name| matches!(name.text().to_string().as_str(), "to_string" | "to_vec")),
        _ => false,
    }
}

#[derive(PartialEq, Eq)]
enum Literal {
    Integer(i128),
    Text(String),
    Character(char),
    Truth(bool),
}

/// Two literals of one kind that hold different values.
fn literals_differ(one: &ast::Expr, other: &ast::Expr) -> bool {
    match (literal(one), literal(other)) {
        (Some(one), Some(other)) => {
            std::mem::discriminant(&one) == std::mem::discriminant(&other) && one != other
        }
        _ => false,
    }
}

/// A literal, a negated integer, or an owned copy of a string literal.
fn literal(value: &ast::Expr) -> Option<Literal> {
    match value {
        ast::Expr::Literal(value) => match value.kind() {
            ast::LiteralKind::IntNumber(number) => {
                Some(Literal::Integer(i128::try_from(number.value().ok()?).ok()?))
            }
            ast::LiteralKind::String(text) => Some(Literal::Text(text.value().ok()?.to_string())),
            ast::LiteralKind::Char(character) => Some(Literal::Character(character.value().ok()?)),
            ast::LiteralKind::Bool(truth) => Some(Literal::Truth(truth)),
            _ => None,
        },
        ast::Expr::PrefixExpr(negated) if negated.op_kind() == Some(ast::UnaryOp::Neg) => {
            match literal(&negated.expr()?)? {
                Literal::Integer(number) => Some(Literal::Integer(-number)),
                _ => None,
            }
        }
        ast::Expr::MethodCallExpr(call) => {
            let method = call.name_ref()?.text().to_string();
            matches!(method.as_str(), "to_string" | "to_owned" | "into")
                .then(|| literal(&call.receiver()?))
                .flatten()
                .filter(|copied| matches!(copied, Literal::Text(_)))
        }
        ast::Expr::CallExpr(call) if call.expr()?.syntax().text() == "String::from" => {
            literal(&call.arg_list()?.args().next()?)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
