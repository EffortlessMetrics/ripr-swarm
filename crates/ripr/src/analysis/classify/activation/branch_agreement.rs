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
//! `A` and `B` are each read only as a plain integer literal or the compared
//! parameter itself. Any other shape, or a branch with statements, is not
//! read, and every separating input keeps today's reading.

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
        let offset = line.checked_sub(owner.start_line)?;
        let text = owner.body.as_str();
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
mod tests {
    use super::BranchAgreement;
    use crate::analysis::facts::{FunctionSourceRole, FunctionSummary, SharedFactSlice};
    use crate::domain::SymbolId;
    use std::path::PathBuf;

    fn owner(body: &str) -> FunctionSummary {
        FunctionSummary {
            id: SymbolId("src/lib.rs::cap".to_string()),
            name: "cap".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: body.lines().count(),
            body: body.into(),
            calls: SharedFactSlice::empty(),
            returns: Vec::new(),
            literals: SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: SharedFactSlice::empty(),
            let_bindings: SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        }
    }

    #[test]
    fn a_guard_whose_return_equals_the_tail_agrees_at_that_input_only() {
        let guard = owner(
            "pub fn cap(n: u32) -> u32 {\n    if n >= 12 {\n        return 10;\n    }\n    n\n}\n",
        );
        let read = BranchAgreement::read(&guard, 2, "n");
        assert!(read.as_ref().is_some_and(|read| read.agrees_at(10)));
        assert!(read.as_ref().is_some_and(|read| !read.agrees_at(11)));
        let tail = owner("pub fn cap(n: u32) -> u32 {\n    if n > 150 { 100 } else { n }\n}\n");
        let read = BranchAgreement::read(&tail, 2, "n");
        assert!(read.as_ref().is_some_and(|read| read.agrees_at(100)));
        assert!(read.as_ref().is_some_and(|read| !read.agrees_at(120)));
    }

    #[test]
    fn other_shapes_are_not_read() {
        for body in [
            // A statement between the guard and the tail.
            "pub fn cap(n: u32) -> u32 {\n    if n >= 12 {\n        return 10;\n    }\n    let m = n;\n    m\n}\n",
            // A computed branch value.
            "pub fn cap(n: u32) -> u32 {\n    if n >= 12 {\n        return n - 2;\n    }\n    n\n}\n",
            // Another parameter.
            "pub fn cap(n: u32, k: u32) -> u32 {\n    if n >= 12 {\n        return k;\n    }\n    n\n}\n",
            // An `else if` chain.
            "pub fn cap(n: u32) -> u32 {\n    if n > 150 { 100 } else if n > 9 { 9 } else { n }\n}\n",
        ] {
            assert!(
                BranchAgreement::read(&owner(body), 2, "n").is_none(),
                "{body}"
            );
        }
    }
}
