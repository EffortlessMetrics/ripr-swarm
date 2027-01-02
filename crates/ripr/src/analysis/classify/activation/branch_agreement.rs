//! #20308: an input that separates a moved threshold's two comparisons only
//! tells the two versions apart when the branches it picks between return
//! different values there.
//!
//! `if n >= 10 { return 10; } n` moved to `n >= 12` takes the guard for
//! `cap(10)` before the edit and the tail after it, but both return 10. The
//! moved-threshold reading (#19067) named 10 as a separating input, so an
//! exact `assert_eq!(cap(10), 10)` read as a boundary test. This reading
//! covers two shapes around the `if` whose condition is the changed
//! comparison:
//!
//! - a guard statement `if <cmp> { return A; }` right before the body's tail
//!   `B`, with nothing between them;
//! - the body's tail `if <cmp> { A } else { B }`.
//!
//! `A` and `B` are each read only as a plain integer literal, with or without
//! a sign, or as the compared parameter itself. Any other shape, or a branch
//! with statements, is not read, and every separating input keeps today's
//! reading.

use super::moved_threshold::plain_integer;
use crate::analysis::facts::FunctionSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasName};
use ra_ap_syntax::{AstNode, TextRange, TextSize};

/// What one branch returns: a fixed integer or the compared parameter.
#[derive(Clone, Copy)]
enum Returned {
    Literal(i128),
    Parameter,
}

impl Returned {
    fn read(expr: &ast::Expr, parameter: &str) -> Option<Self> {
        match expr {
            ast::Expr::ParenExpr(paren) => Self::read(&paren.expr()?, parameter),
            ast::Expr::Literal(_) => {
                plain_integer(&expr.syntax().text().to_string()).map(Self::Literal)
            }
            // `-10`: the sign is no part of the literal (#22578).
            ast::Expr::PrefixExpr(negated)
                if matches!(negated.op_kind(), Some(ast::UnaryOp::Neg)) =>
            {
                let ast::Expr::Literal(literal) = negated.expr()? else {
                    return None;
                };
                let value = plain_integer(&literal.syntax().text().to_string())?;
                Some(Self::Literal(value.checked_neg()?))
            }
            ast::Expr::PathExpr(path) => {
                let path = path.path()?;
                (path.qualifier().is_none() && path.segment()?.name_ref()?.text() == parameter)
                    .then_some(Self::Parameter)
            }
            _ => None,
        }
    }

    fn at(self, value: i128) -> i128 {
        match self {
            Self::Literal(literal) => literal,
            Self::Parameter => value,
        }
    }
}

/// The two branch values around the changed comparison on `line`, when the
/// owner has one of the shapes above.
pub(super) struct BranchAgreement {
    taken: Returned,
    other: Returned,
}

impl BranchAgreement {
    pub(super) fn read(owner: &FunctionSummary, line: usize, parameter: &str) -> Option<Self> {
        Self::read_text(
            owner.body.as_str(),
            line.checked_sub(owner.start_line)?,
            parameter,
        )
    }

    /// [`BranchAgreement::read`] for the innermost function of the whole file
    /// `source` that holds the 1-based `line`.
    pub(super) fn read_in_file(source: &str, line: usize, parameter: &str) -> Option<Self> {
        let changed = source
            .split_inclusive('\n')
            .take(line.checked_sub(1)?)
            .map(str::len)
            .sum::<usize>();
        let changed = TextSize::try_from(changed).ok()?;
        let file = parse_clean_source_file_memoized(source)?.tree();
        let function = file
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(|function| function.syntax().text_range().contains(changed))
            .last()?;
        let start = usize::from(function.syntax().text_range().start());
        let above = source
            .get(start..usize::from(changed))?
            .matches('\n')
            .count();
        Self::read_text(&function.syntax().text().to_string(), above, parameter)
    }

    /// The branch values around the comparison `offset` lines below the first
    /// line of the function `text`.
    fn read_text(text: &str, offset: usize, parameter: &str) -> Option<Self> {
        let mut start = 0usize;
        for _ in 0..offset {
            start += text.get(start..)?.find('\n')? + 1;
        }
        let end = text
            .get(start..)?
            .find('\n')
            .map_or(text.len(), |at| start + at);
        let line_range = TextRange::new(
            TextSize::try_from(start).ok()?,
            TextSize::try_from(end).ok()?,
        );
        let file = parse_clean_source_file_memoized(text)?.tree();
        let function = file.syntax().descendants().find_map(ast::Fn::cast)?;
        function.name()?;
        let body = function.body()?.stmt_list()?;
        let on_line = |branch: &ast::IfExpr| {
            branch.condition().is_some_and(|condition| {
                matches!(
                    &condition,
                    ast::Expr::BinExpr(bin) if matches!(bin.op_kind(), Some(ast::BinaryOp::CmpOp(_)))
                ) && line_range.contains(condition.syntax().text_range().start())
            })
        };
        let tail = body.tail_expr()?;
        // The body's tail `if <cmp> { A } else { B }`.
        if let ast::Expr::IfExpr(branch) = &tail
            && on_line(branch)
        {
            let ast::ElseBranch::Block(other) = branch.else_branch()? else {
                return None;
            };
            return Some(Self {
                taken: Returned::read(&only_tail(&branch.then_branch()?)?, parameter)?,
                other: Returned::read(&only_tail(&other)?, parameter)?,
            });
        }
        // A guard `if <cmp> { return A; }` as the last statement before `B`.
        let ast::Stmt::ExprStmt(statement) = body.statements().last()? else {
            return None;
        };
        let ast::Expr::IfExpr(guard) = statement.expr()? else {
            return None;
        };
        if !on_line(&guard) || guard.else_branch().is_some() {
            return None;
        }
        let then = guard.then_branch()?;
        let returned = match (
            then.statements().collect::<Vec<_>>().as_slice(),
            then.tail_expr(),
        ) {
            ([], Some(ast::Expr::ReturnExpr(ret))) => ret.expr()?,
            ([ast::Stmt::ExprStmt(only)], None) => match only.expr()? {
                ast::Expr::ReturnExpr(ret) => ret.expr()?,
                _ => return None,
            },
            _ => return None,
        };
        Some(Self {
            taken: Returned::read(&returned, parameter)?,
            other: Returned::read(&tail, parameter)?,
        })
    }

    /// Whether both branches return the same value when the compared
    /// parameter is `value`.
    pub(super) fn agrees_at(&self, value: i128) -> bool {
        self.taken.at(value) == self.other.at(value)
    }
}

/// The block's tail expression when it holds nothing else.
fn only_tail(block: &ast::BlockExpr) -> Option<ast::Expr> {
    let list = block.stmt_list()?;
    list.statements()
        .next()
        .is_none()
        .then(|| list.tail_expr())
        .flatten()
}

#[cfg(test)]
mod tests;
