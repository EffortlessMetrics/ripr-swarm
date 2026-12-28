//! The lines a probe on one line can stand for.
//!
//! A probe names the line its code starts on, or the line of one operand. The
//! code it stands for is taken as the whole statement, `match` arm or
//! declaration around that line. The bodies of a block (`if`, a loop, `match`,
//! `fn`, `impl`) are left out, because their statements have probes of their
//! own. A block inside a larger statement (`let k = if a { 1 } else { 2 };`, a
//! closure argument) is part of that statement's value and stays in.

use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken, TextSize,
    ast::{self, HasLoopBody},
};
use std::collections::BTreeSet;

pub(super) struct CoveredLines {
    root: SyntaxNode,
    /// The byte offset each line starts at, then the length of the text.
    starts: Vec<usize>,
}

impl CoveredLines {
    /// `None` when `source` does not parse.
    pub(super) fn read(source: &str) -> Option<Self> {
        let root = parse_clean_source_file(source)?.tree().syntax().clone();
        let mut starts = vec![0];
        for line in source.split_inclusive('\n') {
            starts.push(starts.last()? + line.len());
        }
        Some(Self { root, starts })
    }

    /// The lines that hold code of the statements around `line` (1-based), or
    /// `None` when `line` holds no code in one.
    pub(super) fn around(&self, line: usize) -> Option<BTreeSet<usize>> {
        let (start, end) = (
            *self.starts.get(line.checked_sub(1)?)?,
            *self.starts.get(line)?,
        );
        let mut token = self
            .root
            .token_at_offset(TextSize::try_from(start).ok()?)
            .right_biased();
        let mut units: Vec<SyntaxNode> = Vec::new();
        while let Some(here) = token {
            if usize::from(here.text_range().start()) >= end {
                break;
            }
            if !here.kind().is_trivia() {
                let unit = here.parent_ancestors().find(is_unit)?;
                if !units.contains(&unit) {
                    units.push(unit);
                }
            }
            token = here.next_token();
        }
        if units.is_empty() {
            return None;
        }
        let mut lines = BTreeSet::new();
        for unit in &units {
            let bodies = bodies(unit);
            for token in unit
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| !token.kind().is_trivia())
                .filter(|token| !inside_one_of(token, &bodies))
            {
                let range = token.text_range();
                let last = range.end() - TextSize::from(1);
                lines.extend(self.line_of(range.start())..=self.line_of(last));
            }
        }
        Some(lines)
    }

    fn line_of(&self, offset: TextSize) -> usize {
        self.starts
            .partition_point(|start| *start <= usize::from(offset))
    }
}

/// A statement, a block's last expression, a `match` arm, or a declaration.
fn is_unit(node: &SyntaxNode) -> bool {
    ast::Stmt::can_cast(node.kind())
        || ast::Item::can_cast(node.kind())
        || matches!(
            node.kind(),
            SyntaxKind::MATCH_ARM | SyntaxKind::RECORD_FIELD | SyntaxKind::VARIANT
        )
        || ast::Expr::can_cast(node.kind())
            && node
                .parent()
                .is_some_and(|parent| parent.kind() == SyntaxKind::STMT_LIST)
}

/// The parts of `unit` whose lines have units of their own.
fn bodies(unit: &SyntaxNode) -> Vec<SyntaxNode> {
    if let Some(arm) = ast::MatchArm::cast(unit.clone()) {
        return arm.expr().map(block_bodies).unwrap_or_default();
    }
    if let Some(statement) = ast::ExprStmt::cast(unit.clone()) {
        return statement.expr().map(block_bodies).unwrap_or_default();
    }
    if let Some(tail) = ast::Expr::cast(unit.clone()) {
        return block_bodies(tail);
    }
    if let Some(function) = ast::Fn::cast(unit.clone()) {
        return function
            .body()
            .map(|body| body.syntax().clone())
            .into_iter()
            .collect();
    }
    unit.children()
        .filter(|child| {
            matches!(
                child.kind(),
                SyntaxKind::ASSOC_ITEM_LIST
                    | SyntaxKind::ITEM_LIST
                    | SyntaxKind::EXTERN_ITEM_LIST
                    | SyntaxKind::RECORD_FIELD_LIST
                    | SyntaxKind::VARIANT_LIST
            )
        })
        .collect()
}

fn block_bodies(expression: ast::Expr) -> Vec<SyntaxNode> {
    let body = |block: Option<ast::BlockExpr>| block.map(|block| block.syntax().clone());
    match expression {
        ast::Expr::IfExpr(choice) => {
            let mut bodies: Vec<_> = body(choice.then_branch()).into_iter().collect();
            match choice.else_branch() {
                Some(ast::ElseBranch::Block(block)) => bodies.push(block.syntax().clone()),
                Some(ast::ElseBranch::IfExpr(next)) => {
                    bodies.extend(block_bodies(ast::Expr::IfExpr(next)));
                }
                None => {}
            }
            bodies
        }
        ast::Expr::MatchExpr(choice) => choice
            .match_arm_list()
            .map(|arms| arms.syntax().clone())
            .into_iter()
            .collect(),
        ast::Expr::ForExpr(repeat) => body(repeat.loop_body()).into_iter().collect(),
        ast::Expr::WhileExpr(repeat) => body(repeat.loop_body()).into_iter().collect(),
        ast::Expr::LoopExpr(repeat) => body(repeat.loop_body()).into_iter().collect(),
        ast::Expr::BlockExpr(block) => vec![block.syntax().clone()],
        _ => Vec::new(),
    }
}

/// Whether `token` is inside one of `bodies`; a body's own braces are not.
fn inside_one_of(token: &SyntaxToken, bodies: &[SyntaxNode]) -> bool {
    bodies.iter().any(|body| {
        let (outer, inner) = (body.text_range(), token.text_range());
        outer.contains_range(inner) && inner.start() != outer.start() && inner.end() != outer.end()
    })
}

#[cfg(test)]
mod tests;
