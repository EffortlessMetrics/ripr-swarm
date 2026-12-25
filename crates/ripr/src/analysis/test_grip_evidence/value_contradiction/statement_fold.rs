//! One owner version run statement by statement (#21486).
//!
//! The token fold evaluates a body that is one expression. A body with a
//! `let`, an assignment, an early `return` or a loop stopped it, so the two
//! versions of such an owner were never compared and a test on which both
//! agree kept its credit.
//!
//! This reads a free function whose parameters all have one primitive integer
//! type and whose result is that type or `bool`, from its own text alone: a
//! name that the function does not bind gives no answer. The [typed
//! run](super::typed_run) evaluates it.

use super::Value;
use super::typed_run::IntegerFunction;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, BinaryOp};

/// One function body with statements.
pub(super) struct StatementBody(IntegerFunction);

impl StatementBody {
    /// `None` for a body the token fold already reads and for every shape
    /// the typed run refuses.
    pub(super) fn read(text: &str) -> Option<Self> {
        let parse = parse_clean_source_file(text)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let nested = function.syntax().ancestors().skip(1).any(|ancestor| {
            ast::Impl::can_cast(ancestor.kind())
                || ast::Trait::can_cast(ancestor.kind())
                || ast::Fn::can_cast(ancestor.kind())
        });
        let runs_statements = function.body()?.syntax().descendants().any(|node| {
            ast::LetStmt::can_cast(node.kind())
                || ast::ReturnExpr::can_cast(node.kind())
                || ast::WhileExpr::can_cast(node.kind())
                || ast::LoopExpr::can_cast(node.kind())
                || ast::ForExpr::can_cast(node.kind())
                || ast::BinExpr::cast(node)
                    .is_some_and(|bin| matches!(bin.op_kind(), Some(BinaryOp::Assignment { .. })))
        });
        if nested || !runs_statements {
            return None;
        }
        IntegerFunction::read(text).map(Self)
    }

    /// The function's result at `arguments`.
    pub(super) fn run(&self, arguments: &[i128]) -> Option<Value> {
        self.0.run(arguments)
    }
}

#[cfg(test)]
mod tests;
