//! #20727: an operator swap that changes nothing while one operand is zero,
//! where the owner reads that operand from its receiver's state.
//!
//! `idx * 64` and `idx / 64` agree at `idx == 0`. The same-value fold answers
//! that for an operand it can read at the test's inputs. A local the owner
//! binds from `self` is not one of them, so a pin on the result does not show
//! that the two versions differ there. Withhold only: every unread shape is
//! `false` and keeps today's reading.

use crate::analysis::facts::FunctionSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasName},
};

/// Whether the one difference between `before` and `after` is an operator
/// that is neutral at a zero operand, and that operand is a local `owner`
/// binds from `self`.
pub(in crate::analysis) fn a_state_local_may_hide_the_operator(
    owner: &FunctionSummary,
    before: &str,
    after: &str,
) -> bool {
    if before == after || !owner.body.contains("self") {
        return false;
    }
    let Some(operands) = swapped_operator_operands(before, after) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file_memoized(owner.body.as_str()) else {
        return false;
    };
    operands
        .iter()
        .any(|name| local_is_read_from_self(parse.tree().syntax(), name))
}

/// The plain names whose zero makes the two versions agree, when they are one
/// expression apart from one binary operator.
fn swapped_operator_operands(before: &str, after: &str) -> Option<Vec<String>> {
    let (old, new) = (expression(before)?, expression(after)?);
    let operators = |root: &SyntaxNode| -> Vec<ast::BinExpr> {
        root.descendants().filter_map(ast::BinExpr::cast).collect()
    };
    let tokens = |root: &SyntaxNode| -> Vec<(usize, String)> {
        root.descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .map(|token| (token.text_range().start().into(), token.text().to_string()))
            .collect()
    };
    let (old_tokens, new_tokens) = (tokens(&old), tokens(&new));
    if old_tokens.len() != new_tokens.len() {
        return None;
    }
    let mut changed = old_tokens
        .iter()
        .zip(&new_tokens)
        .filter(|((_, old), (_, new))| old != new);
    let (Some(((old_at, old_operator), (new_at, new_operator))), None) =
        (changed.next(), changed.next())
    else {
        return None;
    };
    let operation = |root: &SyntaxNode, at: usize| {
        operators(root).into_iter().find(|expression| {
            expression
                .op_token()
                .is_some_and(|token| usize::from(token.text_range().start()) == at)
        })
    };
    // Both operators are of one precedence below, so the operands are the same.
    operation(&old, *old_at)?;
    let new = operation(&new, *new_at)?;
    let (left, right) = (new.lhs()?, new.rhs()?);
    let family = |operator: &str| match operator {
        "*" | "/" | "%" => Some(Neutral::Left),
        "+" | "-" => Some(Neutral::Right),
        "<<" | ">>" => Some(Neutral::Either),
        _ => None,
    };
    let neutral = family(old_operator)?;
    if family(new_operator)? != neutral {
        return None;
    }
    // `0 - x` is not `0 + x`, and `x / 0` does not return.
    let left = (neutral != Neutral::Right).then_some(left);
    let right = (neutral != Neutral::Left).then_some(right);
    let mut names = Vec::new();
    for operand in [left, right].into_iter().flatten() {
        names_that_zero(&operand, &mut names);
    }
    (!names.is_empty()).then_some(names)
}

/// The operand whose zero makes the operators of a family agree.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Neutral {
    Left,
    Right,
    Either,
}

fn expression(text: &str) -> Option<SyntaxNode> {
    let text = text.trim().trim_end_matches(';');
    let parse = parse_clean_source_file_memoized(&format!("fn f() {{ {text} }}"))?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    Some(function.body()?.syntax().clone())
}

/// The plain names whose zero makes `operand` zero: the name itself, a factor
/// of a product (`idx * 64`), the left side of `/`, `%` and a shift, and any
/// of these behind parentheses or a cast.
fn names_that_zero(operand: &ast::Expr, names: &mut Vec<String>) {
    match operand {
        ast::Expr::ParenExpr(inner) => {
            if let Some(inner) = inner.expr() {
                names_that_zero(&inner, names);
            }
        }
        ast::Expr::CastExpr(inner) => {
            if let Some(inner) = inner.expr() {
                names_that_zero(&inner, names);
            }
        }
        ast::Expr::BinExpr(expression) => {
            let operator = expression.op_token().map(|token| token.text().to_string());
            let (left, right) = match operator.as_deref() {
                Some("*" | "&") => (expression.lhs(), expression.rhs()),
                Some("/" | "%" | "<<" | ">>") => (expression.lhs(), None),
                _ => return,
            };
            for side in [left, right].into_iter().flatten() {
                names_that_zero(&side, names);
            }
        }
        other => {
            let name = other.syntax().text().to_string();
            if is_plain_name(&name) {
                names.push(name);
            }
        }
    }
}

fn is_plain_name(text: &str) -> bool {
    text != "self"
        && !text.starts_with(|first: char| first.is_ascii_digit())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Whether a `let` (or `let ... else`, `if let`) pattern binds `name` from an
/// initializer that reads `self`.
fn local_is_read_from_self(owner: &SyntaxNode, name: &str) -> bool {
    let binds = |pattern: Option<ast::Pat>| {
        pattern.is_some_and(|pattern| {
            pattern
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .any(|bound| bound.name().is_some_and(|bound| bound.text() == name))
        })
    };
    let reads_self = |initializer: Option<ast::Expr>| {
        initializer.is_some_and(|initializer| {
            initializer
                .syntax()
                .descendants()
                .filter_map(ast::NameRef::cast)
                .any(|read| read.text() == "self")
        })
    };
    owner.descendants().any(|node| {
        if let Some(statement) = ast::LetStmt::cast(node.clone()) {
            return binds(statement.pat()) && reads_self(statement.initializer());
        }
        ast::LetExpr::cast(node)
            .is_some_and(|condition| binds(condition.pat()) && reads_self(condition.expr()))
    })
}

#[cfg(test)]
mod tests;
