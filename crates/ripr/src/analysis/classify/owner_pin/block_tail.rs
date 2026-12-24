//! #20287: an owner call that is the tail of a plain block operand.
//!
//! `assert_eq!({ let y = 6; cut(y) }, 3);` evaluates `cut(6)` exactly once
//! and compares its value, as `assert_eq!(cut(6), 3);` does. The block is
//! read as its tail only in one closed form:
//!
//! - the operand is one block, possibly in parentheses, with no label, no
//!   `unsafe`/`async`/`const`/`try` modifier and no attribute;
//! - every statement is `let <name> = <literal>;` with a plain immutable
//!   name, no type annotation, no `else`, no attribute, and an integer,
//!   `bool` or `char` literal; no two statements bind one name;
//! - the tail is one path-spelled call holding no macro call, closure,
//!   nested block or item, so it declares nothing and runs in place;
//! - its arguments name nothing but the block's own bindings (a name bound
//!   outside the block has a value this reading does not see), and every
//!   such mention is the whole one-segment path expression, never a callee,
//!   a field, a method or a path segment.
//!
//! The reading is the tail with each bound name written as its literal.
//! Anything else returns `None`, and the caller keeps its own reading: a
//! `use` or an item in the block could supply another value, and a `mut`
//! binding could change before the call. The caller still applies every
//! identity, value and execution gate to the returned call text.

use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxKind,
    ast::{self, HasArgList, HasAttrs, HasName},
};
use std::collections::BTreeMap;

/// The tail of `operand` under the module's closed form, with the block's
/// literal bindings written in place.
pub(super) fn block_tail_reading(operand: &str) -> Option<String> {
    // Only an operand that opens a block or a parenthesis can be one.
    if !operand.trim_start().starts_with(['{', '(']) {
        return None;
    }
    let wrapped = format!("fn ripr_operand() {{ let _ = ({operand}\n); }}");
    let parse = parse_clean_source_file_memoized(&wrapped)?;
    let mut expression = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?
        .initializer()?;
    while let ast::Expr::ParenExpr(inner) = &expression {
        if inner.attrs().next().is_some() {
            return None;
        }
        expression = inner.expr()?;
    }
    let ast::Expr::BlockExpr(block) = expression else {
        return None;
    };
    if block.label().is_some() || block.modifier().is_some() || block.attrs().next().is_some() {
        return None;
    }
    let list = block.stmt_list()?;
    if list.attrs().next().is_some() {
        return None;
    }
    let mut bound: BTreeMap<String, String> = BTreeMap::new();
    for statement in list.statements() {
        let ast::Stmt::LetStmt(binding) = statement else {
            return None;
        };
        if binding.attrs().next().is_some()
            || binding.let_else().is_some()
            || binding.ty().is_some()
        {
            return None;
        }
        let ast::Pat::IdentPat(pattern) = binding.pat()? else {
            return None;
        };
        if pattern.mut_token().is_some()
            || pattern.ref_token().is_some()
            || pattern.pat().is_some()
            || pattern.attrs().next().is_some()
        {
            return None;
        }
        let ast::Expr::Literal(literal) = binding.initializer()? else {
            return None;
        };
        if literal.attrs().next().is_some()
            || !matches!(
                literal.token().kind(),
                SyntaxKind::INT_NUMBER
                    | SyntaxKind::CHAR
                    | SyntaxKind::TRUE_KW
                    | SyntaxKind::FALSE_KW
            )
        {
            return None;
        }
        let name = pattern.name()?.text().to_string();
        if name.starts_with("r#")
            || bound
                .insert(name, literal.token().text().to_string())
                .is_some()
        {
            return None;
        }
    }
    let tail = list.tail_expr()?;
    let tail_node = tail.syntax();
    if tail_node.descendants().any(|node| {
        matches!(
            node.kind(),
            SyntaxKind::MACRO_CALL
                | SyntaxKind::MACRO_EXPR
                | SyntaxKind::CLOSURE_EXPR
                | SyntaxKind::BLOCK_EXPR
                | SyntaxKind::LET_EXPR
                | SyntaxKind::ATTR
        ) || ast::Item::can_cast(node.kind())
    }) {
        return None;
    }
    // One path-spelled call whose arguments name nothing but the block's
    // own literals: a name bound outside the block has a value this reading
    // does not see.
    let ast::Expr::CallExpr(call) = &tail else {
        return None;
    };
    let ast::Expr::PathExpr(_) = call.expr()? else {
        return None;
    };
    let arguments = call.arg_list()?;
    if arguments
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| {
            matches!(
                token.kind(),
                SyntaxKind::IDENT
                    | SyntaxKind::SELF_KW
                    | SyntaxKind::CRATE_KW
                    | SyntaxKind::SUPER_KW
            ) && !bound.contains_key(token.text())
        })
    {
        return None;
    }
    let start = usize::from(tail_node.text_range().start());
    let mut text = tail_node.text().to_string();
    // Right to left, so earlier offsets stay valid.
    let mut edits: Vec<(usize, usize, &str)> = Vec::new();
    for token in tail_node
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT)
    {
        let Some(literal) = bound.get(token.text()) else {
            continue;
        };
        let path_expr = token
            .parent()
            .filter(|node| node.kind() == SyntaxKind::NAME_REF)
            .and_then(|node| node.parent())
            .filter(|node| node.kind() == SyntaxKind::PATH_SEGMENT)
            .and_then(|node| node.parent())
            .filter(|node| node.kind() == SyntaxKind::PATH)
            .and_then(|node| node.parent())
            .filter(|node| node.kind() == SyntaxKind::PATH_EXPR)?;
        // The whole path is the one name: no qualifier, generics or `::`.
        if path_expr.text() != token.text() {
            return None;
        }
        // A callee (`y(..)`) is not a value read of the binding.
        if path_expr.parent().is_some_and(|parent| {
            ast::CallExpr::cast(parent)
                .and_then(|call| call.expr())
                .is_some_and(|callee| callee.syntax() == &path_expr)
        }) {
            return None;
        }
        let range = token.text_range();
        edits.push((
            usize::from(range.start()) - start,
            usize::from(range.end()) - start,
            literal.as_str(),
        ));
    }
    for (from, to, literal) in edits.into_iter().rev() {
        text.replace_range(from..to, literal);
    }
    Some(text)
}

#[cfg(test)]
mod tests;
