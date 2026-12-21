//! #18694: an error value built inside a closure or `async` block is that
//! body's value, not the owner's. The owner may never run the body (an
//! uncalled `let _f = || ..`, a dropped `async { .. }`), and when it does the
//! value leaves through the body's caller, not through the owner's own exits.
//! An exact pin on the owner's result therefore cannot credit the changed
//! line merely because another owner exit builds the same variant.
//!
//! The scope is read from the bounded parser: the innermost function-like
//! node (`fn`, closure, `async` block) that covers the changed error
//! construction decides. A nested `fn` is a separate item that other rules
//! already read; only a closure or `async` block that is not a call argument
//! answers `true` here (see the end of the function). An
//! owner body the parser refuses, or a line outside it, answers `false` and
//! keeps the existing reading.

use super::super::super::rust_index::FunctionSummary;
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::Probe;
use ra_ap_syntax::{AstNode, TextSize, ast, ast::HasName};

fn owner_body_line_start(owner: &FunctionSummary, line: usize) -> Option<usize> {
    let offset = line.checked_sub(owner.start_line)?;
    if offset == 0 {
        Some(0)
    } else {
        owner
            .body
            .match_indices('\n')
            .nth(offset - 1)
            .map(|(position, _)| position + 1)
    }
}

fn line_byte_anchor(
    owner: &FunctionSummary,
    line: usize,
    prefer: Option<&str>,
) -> Option<TextSize> {
    let line_start = owner_body_line_start(owner, line)?;
    let line_text = owner
        .body
        .get(line_start..)?
        .split('\n')
        .next()
        .unwrap_or_default();
    let anchor = prefer
        .and_then(|text| line_text.find(text))
        .or_else(|| line_text.find("return"))
        .or_else(|| line_text.find(|ch: char| !ch.is_whitespace()))?;
    let byte = line_start.checked_add(anchor)?;
    u32::try_from(byte).ok().map(TextSize::from)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PredicateFlowScope {
    OwnerBody,
    NestedEnclosure(ra_ap_syntax::TextRange),
}

fn predicate_flow_scope_key(
    root: &ra_ap_syntax::SyntaxNode,
    owner_fn: &ast::Fn,
    anchor: TextSize,
) -> Option<PredicateFlowScope> {
    let scope = innermost_enclosing_scope(root, anchor)?;
    if deferred_closure_or_async_scope(&scope) {
        return Some(PredicateFlowScope::NestedEnclosure(scope.text_range()));
    }
    if ast::Fn::can_cast(scope.kind()) && scope != *owner_fn.syntax() {
        return Some(PredicateFlowScope::NestedEnclosure(scope.text_range()));
    }
    Some(PredicateFlowScope::OwnerBody)
}

/// `nearest_return` may credit only a return in the same flow scope as the probe:
/// owner-body probes need owner-body returns; nested probes need returns in that
/// same closure, `async` block, or nested `fn`.
pub(super) fn predicate_return_matches_probe_enclosure(
    probe: &Probe,
    owner_fn: &FunctionSummary,
    return_line: usize,
) -> bool {
    let Some(probe_anchor) = predicate_probe_line_byte_anchor(owner_fn, probe) else {
        return false;
    };
    let Some(return_anchor) = line_byte_anchor(owner_fn, return_line, None) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(&owner_fn.body) else {
        return false;
    };
    let tree = parse.tree();
    let root = tree.syntax();
    let Some(owner_fn_node) = root.children().find_map(ast::Fn::cast) else {
        return false;
    };
    let Some(probe_scope) = predicate_flow_scope_key(root, &owner_fn_node, probe_anchor) else {
        return false;
    };
    let Some(return_scope) = predicate_flow_scope_key(root, &owner_fn_node, return_anchor) else {
        return false;
    };
    if probe_scope == return_scope {
        return true;
    }
    matches!(return_scope, PredicateFlowScope::OwnerBody)
        && predicate_in_uncalled_let_bound_closure(probe, owner_fn)
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn let_binding_is_unread(owner: &FunctionSummary, name: &str) -> bool {
    if name.starts_with("r#") {
        return false;
    }
    let bytes = owner.body.as_bytes();
    owner
        .body
        .match_indices(name)
        .filter(|(start, text)| {
            let before_ok = *start == 0
                || !bytes
                    .get(start - 1)
                    .is_some_and(|byte| is_ident_byte(*byte));
            let after_ok = !bytes
                .get(start + text.len())
                .is_some_and(|byte| is_ident_byte(*byte));
            before_ok && after_ok
        })
        .count()
        == 1
}

fn predicate_in_uncalled_let_bound_closure(probe: &Probe, owner_fn: &FunctionSummary) -> bool {
    let Some(offset) = probe.location.line.checked_sub(owner_fn.start_line) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(&owner_fn.body) else {
        return false;
    };
    let mut lets = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
        .filter(|statement| {
            let start = usize::from(statement.syntax().text_range().start());
            owner_fn.body.get(..start).is_some_and(|before| {
                before.bytes().filter(|byte| *byte == b'\n').count() == offset
            })
        });
    let Some(statement) = lets.next() else {
        return false;
    };
    if lets.next().is_some() || statement.let_else().is_some() {
        return false;
    }
    let Some(mut initializer) = statement.initializer() else {
        return false;
    };
    while let ast::Expr::ParenExpr(parenthesized) = initializer.clone() {
        let Some(inner) = parenthesized.expr() else {
            return false;
        };
        initializer = inner;
    }
    let ast::Expr::ClosureExpr(closure) = initializer else {
        return false;
    };
    if let Some(body) = closure.body() {
        if body
            .syntax()
            .descendants()
            .any(|node| ast::ReturnExpr::can_cast(node.kind()))
        {
            return false;
        }
    }
    let Some(pat) = statement.pat() else {
        return false;
    };
    match pat {
        ast::Pat::WildcardPat(_) => true,
        ast::Pat::IdentPat(ident)
            if ident.ref_token().is_none() && ident.at_token().is_none() =>
        {
            ident
                .name()
                .is_some_and(|name| let_binding_is_unread(owner_fn, &name.text().to_string()))
        }
        _ => false,
    }
}

fn predicate_probe_line_byte_anchor(owner: &FunctionSummary, probe: &Probe) -> Option<TextSize> {
    let line_start = owner_body_line_start(owner, probe.location.line)?;
    let line = owner
        .body
        .get(line_start..)?
        .split('\n')
        .next()
        .unwrap_or_default();
    let expression = probe.expression.trim();
    let anchor = (!expression.is_empty())
        .then(|| line.find(expression))
        .flatten()
        .or_else(|| line.find(|ch: char| !ch.is_whitespace()))?;
    let byte = line_start.checked_add(anchor)?;
    u32::try_from(byte).ok().map(TextSize::from)
}

fn error_probe_line_byte_anchor(owner: &FunctionSummary, probe: &Probe) -> Option<TextSize> {
    let line_start = owner_body_line_start(owner, probe.location.line)?;
    let line = owner
        .body
        .get(line_start..)?
        .split('\n')
        .next()
        .unwrap_or_default();
    let anchor = line
        .find("Err(")
        .or_else(|| line.find("Err::<"))
        .or_else(|| line.find(|ch: char| !ch.is_whitespace()))?;
    let byte = line_start.checked_add(anchor)?;
    u32::try_from(byte).ok().map(TextSize::from)
}

fn innermost_enclosing_scope(
    root: &ra_ap_syntax::SyntaxNode,
    anchor: TextSize,
) -> Option<ra_ap_syntax::SyntaxNode> {
    root.token_at_offset(anchor)
        .right_biased()
        .into_iter()
        .flat_map(|token| token.parent_ancestors())
        .find(|node| {
            ast::Fn::can_cast(node.kind())
                || ast::ClosureExpr::can_cast(node.kind())
                || ast::BlockExpr::cast(node.clone())
                    .is_some_and(|block| block.async_token().is_some())
        })
}

fn deferred_closure_or_async_scope(scope: &ra_ap_syntax::SyntaxNode) -> bool {
    if ast::ClosureExpr::can_cast(scope.kind()) {
        return !scope
            .parent()
            .is_some_and(|parent| ast::ArgList::can_cast(parent.kind()));
    }
    ast::BlockExpr::cast(scope.clone()).is_some_and(|block| {
        block.async_token().is_some()
            && !scope
                .parent()
                .is_some_and(|parent| ast::ArgList::can_cast(parent.kind()))
    })
}

/// Whether the changed comparison on the probe line sits inside a closure,
/// `async` block, or nested `fn` item rather than directly in the owner's
/// executable body (#16006 review).
pub(super) fn comparison_in_nested_enclosure(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
) -> bool {
    let Some(owner) = owner_fn else {
        return false;
    };
    let Some(anchor) = predicate_probe_line_byte_anchor(owner, probe) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(&owner.body) else {
        return false;
    };
    let tree = parse.tree();
    let root = tree.syntax();
    let Some(owner_fn_node) = root.children().find_map(ast::Fn::cast) else {
        return false;
    };
    let Some(scope) = innermost_enclosing_scope(root, anchor) else {
        return false;
    };
    if deferred_closure_or_async_scope(&scope) {
        return true;
    }
    ast::Fn::can_cast(scope.kind()) && scope != *owner_fn_node.syntax()
}

/// Whether the error construction on the probe line sits inside a closure or
/// `async` block of the owner rather than directly in the owner's body.
pub(super) fn error_built_in_closure_or_async_block(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
) -> bool {
    let Some(owner) = owner_fn else {
        return false;
    };
    let Some(anchor) = error_probe_line_byte_anchor(owner, probe) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(&owner.body) else {
        return false;
    };
    let tree = parse.tree();
    let Some(scope) = innermost_enclosing_scope(tree.syntax(), anchor) else {
        return false;
    };
    if ast::Fn::can_cast(scope.kind()) {
        return false;
    }
    deferred_closure_or_async_scope(&scope)
}

#[cfg(test)]
pub(super) fn predicate_probe_line_byte_anchor_for_test(
    owner: &FunctionSummary,
    probe: &Probe,
) -> Option<TextSize> {
    predicate_probe_line_byte_anchor(owner, probe)
}
