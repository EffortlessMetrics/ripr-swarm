//! Comparisons whose two sides give the same result at their limit (#21839).
//!
//! `if min > 20 { return 20; } min` returns 20 for an input of 20 whichever
//! side runs. A test there passes with the clamp, without it and with the
//! limit moved to `>=`, so it says nothing about the comparison, and asking
//! for it asks for a test that checks nothing. Every clamp, cap and floor has
//! this shape.
//!
//! The reading is textual over the parsed owner and only withholds: the `if`
//! whose whole condition is the comparison must take one side with a single
//! value (`return V;` or a tail `V`) and the other with the `else` tail or the
//! statement right after the `if`, and the two values must read the same once
//! one compared operand is written as the other. A bare assignment of the
//! limit (`if n > top { n = top; }`) is the same clamp. Any other shape keeps
//! its reading, and so does an owner that spells the comparison anywhere else
//! (`let over = n > top;`): the changed line may be that one.

use ra_ap_syntax::{
    AstNode, Edition, SourceFile, SyntaxNode,
    ast::{self, BinaryOp, HasArgList},
};

/// Why ripr asks for no input at such a limit, after the comparison. Kept
/// short: `check` prints it in a listed row (`agent_output_budget`).
pub(in crate::analysis) const SIDES_AGREE_AT_THE_LIMIT: &str =
    "gives the same result on both sides at its limit";

/// Whether every `if` of the function `owner_body` on `comparison` gives the same result on
/// both sides when the compared operands are equal, and at least one does.
pub(in crate::analysis) fn sides_agree_at_the_limit(owner_body: &str, comparison: &str) -> bool {
    let wanted = compact(comparison);
    // Cheap refusal before the parse: only an ordering has a limit here.
    if !wanted.contains(['<', '>']) {
        return false;
    }
    // Parsing an owner past the nesting budget overflows the worker stack.
    if crate::analysis::syntax::rust_nesting_refusal(owner_body).is_some() {
        return false;
    }
    let file = SourceFile::parse(owner_body, Edition::CURRENT).tree();
    let mut agreeing = 0;
    for branch in file.syntax().descendants().filter_map(ast::IfExpr::cast) {
        let Some(condition) = branch.condition().and_then(without_parens) else {
            continue;
        };
        if compact(&condition.syntax().text().to_string()) != wanted {
            continue;
        }
        if !branch_agrees(&branch, &condition) {
            return false;
        }
        agreeing += 1;
    }
    agreeing > 0 && agreeing == times_spelled(file.syntax(), &wanted)
}

/// How often the function spells `comparison`, macro arguments included. A
/// longer path around it (`other.n > 20`) is another comparison.
fn times_spelled(function: &SyntaxNode, comparison: &str) -> usize {
    // A macro argument holds `>=` as two tokens and code holds it as one, so
    // operators are compared by character.
    let pieces = |tokens: Vec<String>| -> Vec<String> {
        tokens
            .into_iter()
            .flat_map(|token| {
                if token
                    .chars()
                    .all(|ch| ch.is_ascii_punctuation() && ch != '_')
                {
                    token.chars().map(String::from).collect()
                } else {
                    vec![token]
                }
            })
            .collect()
    };
    let wanted = pieces(tokens(
        SourceFile::parse(&format!("const _: bool = {comparison};"), Edition::CURRENT)
            .tree()
            .syntax(),
    ));
    // `const _ : bool = <comparison> ;`
    let Some(wanted) = wanted
        .get(5..wanted.len().saturating_sub(1))
        .filter(|wanted| !wanted.is_empty())
    else {
        return 0;
    };
    let written = pieces(tokens(function));
    let is = |at: Option<usize>, text: &str| {
        at.and_then(|at| written.get(at))
            .is_some_and(|token| token == text)
    };
    let joined = |at: usize, end: usize| {
        let (before, second) = (at.checked_sub(1), at.checked_sub(2));
        is(before, ".")
            || is(Some(end), ".")
            || (is(before, ":") && is(second, ":"))
            || (is(Some(end), ":") && is(Some(end + 1), ":"))
    };
    written
        .windows(wanted.len())
        .enumerate()
        .filter(|(at, window)| *window == wanted && !joined(*at, at + wanted.len()))
        .count()
}

fn branch_agrees(branch: &ast::IfExpr, condition: &ast::Expr) -> bool {
    let ast::Expr::BinExpr(comparison) = condition else {
        return false;
    };
    let Some(BinaryOp::CmpOp(ast::CmpOp::Ord { .. })) = comparison.op_kind() else {
        return false;
    };
    let (Some(left), Some(right), Some(then)) =
        (comparison.lhs(), comparison.rhs(), branch.then_branch())
    else {
        return false;
    };
    if !is_plain_operand(&left) || !is_plain_operand(&right) {
        return false;
    }
    let (left, right) = (tokens(left.syntax()), tokens(right.syntax()));
    let same = |one: &ast::Expr, other: &ast::Expr| {
        is_repeatable(one)
            && is_repeatable(other)
            && with_operand(&tokens(one.syntax()), &left, &right)
                == with_operand(&tokens(other.syntax()), &left, &right)
    };
    let Some(taken) = only_value(&then) else {
        return branch.else_branch().is_none() && assigns_the_limit(&then, &left, &right);
    };
    match branch.else_branch() {
        Some(ast::ElseBranch::Block(other)) => match only_value(&other) {
            Some(other) => taken.returned == other.returned && same(&taken.value, &other.value),
            None => false,
        },
        Some(ast::ElseBranch::IfExpr(_)) => false,
        None => {
            taken.returned && next_value(branch).is_some_and(|other| same(&taken.value, &other))
        }
    }
}

struct SideValue {
    value: ast::Expr,
    returned: bool,
}

/// The one value `block` gives: `{ V }`, `{ return V; }` or `{ return V }`.
fn only_value(block: &ast::BlockExpr) -> Option<SideValue> {
    let list = block.stmt_list()?;
    let expression = match (
        list.statements().collect::<Vec<_>>().as_slice(),
        list.tail_expr(),
    ) {
        ([], Some(tail)) => tail,
        ([ast::Stmt::ExprStmt(statement)], None) => statement
            .expr()
            .filter(|expression| matches!(expression, ast::Expr::ReturnExpr(_)))?,
        _ => return None,
    };
    match expression {
        ast::Expr::ReturnExpr(returned) => Some(SideValue {
            value: returned.expr()?,
            returned: true,
        }),
        value => Some(SideValue {
            value,
            returned: false,
        }),
    }
}

/// The value the function gives when `branch` is not taken: the tail or the
/// `return` right after it in the function's own body.
fn next_value(branch: &ast::IfExpr) -> Option<ast::Expr> {
    let statement = branch
        .syntax()
        .parent()
        .filter(|parent| ast::ExprStmt::can_cast(parent.kind()))?;
    let list = statement.parent().and_then(ast::StmtList::cast)?;
    let body = list.syntax().parent().and_then(ast::BlockExpr::cast)?;
    body.syntax().parent().and_then(ast::Fn::cast)?;
    let next = statement.next_sibling()?;
    let expression = match ast::ExprStmt::cast(next.clone()) {
        Some(statement) => statement.expr()?,
        None => {
            let tail = ast::Expr::cast(next)?;
            if let ast::Expr::ReturnExpr(returned) = &tail {
                return returned.expr();
            }
            return Some(tail);
        }
    };
    match expression {
        ast::Expr::ReturnExpr(returned) => returned.expr(),
        _ => None,
    }
}

/// `{ n = top; }` for a comparison of `n` and `top`.
fn assigns_the_limit(block: &ast::BlockExpr, left: &[String], right: &[String]) -> bool {
    let Some(list) = block.stmt_list() else {
        return false;
    };
    let statements: Vec<_> = list.statements().collect();
    let assignment = match (statements.as_slice(), list.tail_expr()) {
        ([ast::Stmt::ExprStmt(statement)], None) => statement.expr(),
        ([], tail) => tail,
        _ => None,
    };
    let Some(ast::Expr::BinExpr(assignment)) = assignment else {
        return false;
    };
    if assignment.op_kind() != Some(BinaryOp::Assignment { op: None }) {
        return false;
    }
    let (Some(target), Some(value)) = (assignment.lhs(), assignment.rhs()) else {
        return false;
    };
    let (target, value) = (tokens(target.syntax()), tokens(value.syntax()));
    (target == left && value == right) || (target == right && value == left)
}

fn without_parens(expression: ast::Expr) -> Option<ast::Expr> {
    match expression {
        ast::Expr::ParenExpr(inner) => without_parens(inner.expr()?),
        other => Some(other),
    }
}

/// A name, field path or literal, with a leading `-` or `*`: reading it twice
/// gives the same value.
fn is_plain_operand(expression: &ast::Expr) -> bool {
    match expression {
        ast::Expr::PathExpr(_) | ast::Expr::Literal(_) => true,
        ast::Expr::FieldExpr(field) => field.expr().is_some_and(|base| is_plain_operand(&base)),
        ast::Expr::PrefixExpr(prefix) => {
            prefix.expr().is_some_and(|inner| is_plain_operand(&inner))
        }
        _ => false,
    }
}

/// A side whose value depends only on what it spells: plain operands,
/// arithmetic on them, and a tuple-variant wrapper (`Some(top)`, `Ok(n)`).
/// A call may answer differently each time, so it is not one.
fn is_repeatable(expression: &ast::Expr) -> bool {
    match expression {
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|inner| is_repeatable(&inner)),
        ast::Expr::CastExpr(cast) => cast.expr().is_some_and(|inner| is_repeatable(&inner)),
        ast::Expr::BinExpr(binary) => {
            matches!(binary.op_kind(), Some(BinaryOp::ArithOp(_)))
                && binary.lhs().is_some_and(|side| is_repeatable(&side))
                && binary.rhs().is_some_and(|side| is_repeatable(&side))
        }
        ast::Expr::CallExpr(call) => {
            let wraps = matches!(call.expr(), Some(ast::Expr::PathExpr(callee))
                if matches!(callee.syntax().text().to_string().as_str(), "Some" | "Ok" | "Err"));
            wraps
                && call
                    .arg_list()
                    .is_some_and(|list| list.args().all(|argument| is_repeatable(&argument)))
        }
        other => is_plain_operand(other),
    }
}

fn tokens(node: &SyntaxNode) -> Vec<String> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect()
}

/// `value` with every whole occurrence of `from` written as `to`. An
/// occurrence next to a `.` is part of a longer path (`min.0`) and stays.
fn with_operand(value: &[String], from: &[String], to: &[String]) -> Vec<String> {
    let mut written = Vec::with_capacity(value.len());
    let mut at = 0;
    while at < value.len() {
        let end = at + from.len();
        let joined =
            |token: Option<&String>| token.is_some_and(|token| token == "." || token == "::");
        if !from.is_empty()
            && value.get(at..end) == Some(from)
            && !joined(at.checked_sub(1).and_then(|before| value.get(before)))
            && !joined(value.get(end))
        {
            written.extend_from_slice(to);
            at = end;
        } else {
            written.extend(value.get(at).cloned());
            at += 1;
        }
    }
    written
}

fn compact(text: &str) -> String {
    let mut text: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
    if let Some(condition) = text.strip_prefix("if") {
        text = condition.trim_end_matches('{').to_string();
    }
    text
}

#[cfg(test)]
#[path = "agreeing_sides_tests.rs"]
mod tests;
