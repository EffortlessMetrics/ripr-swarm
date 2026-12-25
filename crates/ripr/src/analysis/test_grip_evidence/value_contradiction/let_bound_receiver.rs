//! #20423: a method receiver that is a plain local
//! (`let z = ByteSize(0); assert_eq!(z.part(), 0)`) is the value its `let`
//! binds, so the call is `ByteSize(0).part()`. The both-versions fold read
//! only a receiver spelled inside the assertion, and the bound spelling of
//! the same call left the finding `exposed` at a value that cannot tell the
//! versions apart.
//!
//! Invisibility only: the value feeds the one reading that can withhold
//! credit. The rule is deliberately narrow, and any other spelling keeps the
//! unread receiver and today's verdict.

use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken,
    ast::{self, HasAttrs, HasName},
};
use std::collections::BTreeMap;

use super::{fold_expression, is_ident_byte};

/// The value a local holds where an assertion calls the owner on it.
pub(super) struct BoundReceiver {
    pub(super) initializer: ast::Expr,
    /// The type the `let` declares, when it spells one.
    pub(super) declared_type: Option<String>,
    /// The fields written after the `let`, at the value last written.
    pub(super) written_fields: BTreeMap<String, i128>,
}

impl BoundReceiver {
    /// The value `local` holds at every call of `owner` on it in `body`.
    ///
    /// `local` is bound once in the whole test, by a plain `let`, and is not
    /// named outside the scope of that `let`. An immutable binding of a
    /// struct with integer fields then holds its initializer for good. A
    /// `let mut` is read only when the `let`'s own block names the local
    /// first in `local.field = <integer>;` statements and after them only in
    /// calls of the owner, so no loan, method or later write can change it.
    pub(super) fn read(body: &str, local: &str, owner: &str) -> Option<Self> {
        if local.is_empty() || !local.bytes().all(is_ident_byte) {
            return None;
        }
        let head = body.trim_start();
        let source = if head.starts_with("fn ") || head.starts_with("#[") {
            body.to_string()
        } else {
            format!("fn __test() {{\n{body}\n}}")
        };
        let root = parse_clean_source_file_memoized(&source)?.tree();
        let mut binders = root
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(|pattern| pattern.name().is_some_and(|name| name.text() == local));
        let (Some(binder), None) = (binders.next(), binders.next()) else {
            return None;
        };
        if binder.ref_token().is_some() || binder.pat().is_some() {
            return None;
        }
        let binding = binder.syntax().parent().and_then(ast::LetStmt::cast)?;
        if binding.let_else().is_some() || binding.attrs().next().is_some() {
            return None;
        }
        let block = binding.syntax().parent()?;
        let bound_at = binding.syntax().text_range().end();
        let binder_name = binder.name()?.syntax().text_range();
        let in_scope = mentions(root.syntax(), local).all(|mention| {
            let range = mention.text_range();
            range == binder_name
                || (range.start() >= bound_at && block.text_range().contains_range(range))
        });
        if !in_scope || !only_accessed_in_macros(root.syntax(), local) {
            return None;
        }
        let written_fields = if binder.mut_token().is_some() {
            written_fields(&block, &binding, local, owner)?
        } else {
            BTreeMap::new()
        };
        Some(Self {
            initializer: binding.initializer()?,
            declared_type: binding.ty().map(|ty| ty.syntax().text().to_string()),
            written_fields,
        })
    }
}

/// The tokens under `node` that name the local, not a field or method of the
/// same name.
fn mentions<'a>(node: &SyntaxNode, local: &'a str) -> impl Iterator<Item = SyntaxToken> + 'a {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(move |token| {
            token.kind() == SyntaxKind::IDENT
                && token.text() == local
                && neighbour(token, SyntaxToken::prev_token)
                    .is_none_or(|before| before.kind() != SyntaxKind::DOT)
        })
}

/// The next token in the direction `step` that is not a space or a comment.
fn neighbour(
    token: &SyntaxToken,
    step: fn(&SyntaxToken) -> Option<SyntaxToken>,
) -> Option<SyntaxToken> {
    std::iter::successors(step(token), step).find(|token| !token.kind().is_trivia())
}

/// Whether every macro input under `root` names the local only in front of a
/// `.`. The parser leaves a macro input as tokens, where a second binding of
/// the name (`let z =`, `|z|`, `Some(z) =>`) is followed by something else.
fn only_accessed_in_macros(root: &SyntaxNode, local: &str) -> bool {
    mentions(root, local)
        .filter(|mention| {
            mention
                .parent()
                .is_some_and(|parent| parent.kind() == SyntaxKind::TOKEN_TREE)
        })
        .all(|mention| {
            neighbour(&mention, SyntaxToken::next_token)
                .is_some_and(|after| after.kind() == SyntaxKind::DOT)
        })
}

/// The fields of a `let mut` local written before the first call of `owner`
/// on it, or `None` when the block names the local in any other way.
fn written_fields(
    block: &SyntaxNode,
    binding: &ast::LetStmt,
    local: &str,
    owner: &str,
) -> Option<BTreeMap<String, i128>> {
    let mut fields = BTreeMap::new();
    let mut called = false;
    for statement in block
        .children()
        .filter(|child| child.text_range().start() >= binding.syntax().text_range().end())
    {
        if mentions(&statement, local).next().is_none() {
            continue;
        }
        if mentions(&statement, local).all(|mention| calls_owner(&mention, owner)) {
            called = true;
            continue;
        }
        if called {
            return None;
        }
        let (field, value) = field_write(&statement, local)?;
        fields.insert(field, value);
    }
    called.then_some(fields)
}

/// Whether `mention` is the receiver of `local.owner(`.
fn calls_owner(mention: &SyntaxToken, owner: &str) -> bool {
    let next = |token: &SyntaxToken| neighbour(token, SyntaxToken::next_token);
    let Some(dot) = next(mention).filter(|token| token.kind() == SyntaxKind::DOT) else {
        return false;
    };
    let Some(name) = next(&dot).filter(|token| token.text() == owner) else {
        return false;
    };
    next(&name).is_some_and(|token| token.kind() == SyntaxKind::L_PAREN)
}

/// `statement` read as `local.field = <integer>;`.
fn field_write(statement: &SyntaxNode, local: &str) -> Option<(String, i128)> {
    let ast::Expr::BinExpr(write) = ast::ExprStmt::cast(statement.clone())?.expr()? else {
        return None;
    };
    if write.op_kind() != Some(ast::BinaryOp::Assignment { op: None }) {
        return None;
    }
    let ast::Expr::FieldExpr(target) = write.lhs()? else {
        return None;
    };
    if target.expr()?.syntax().text() != local {
        return None;
    }
    let field = match (target.name_ref(), target.index_token()) {
        (Some(name), _) => name.text().to_string(),
        (None, Some(index)) => index.text().to_string(),
        (None, None) => return None,
    };
    let value = write.rhs()?.syntax().text().to_string();
    Some((field, fold_expression(&value, &BTreeMap::new())?))
}
