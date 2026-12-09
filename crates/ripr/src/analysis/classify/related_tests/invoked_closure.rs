//! A test's own `let`-bound closure that the test then calls (#17528).
//!
//! The reach walk reads only syntax the test function executes: declaring a
//! closure does not run its body, so `let check = || m.is_event();` alone
//! credits nothing. This module admits one more executed scope, a closure the
//! test invokes by name:
//!
//! - the closure is the whole initializer of `let name = |..| ..;` (an
//!   identifier pattern without `@`);
//! - `name` is bound exactly once in the test function (no parameter, other
//!   `let`, pattern or nested item spells it), so every `name(..)` after the
//!   `let` is this closure;
//! - a plain `name(..)` call follows the `let` inside the same block, and that
//!   call itself executes: directly, inside another invoked closure (bounded
//!   depth), or as an operand of a standard assertion macro
//!   (`assert!(check())`) whose tokens spell `name (`.
//!
//! A closure passed to a callee (`run(check)`, `v.iter().all(|m| ..)`), one
//! returned or stored, a shadowed name and an unparsed macro invocation all
//! stay unexecuted, so the existing refusal holds. Receiver typing is
//! unchanged: a closure parameter is typed only by its annotation, and a
//! captured binding by the `let` visible around the closure.

use ra_ap_syntax::ast::HasName;
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, ast};

/// Invoked closures nest at most this deep before the walk gives up.
const MAX_CLOSURE_DEPTH: usize = 4;

/// The standard assertion macros whose operands run when the macro does.
const ASSERTION_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
];

/// [`super::node_executes_in`] that also runs through a closure the
/// function binds by `let` and then calls by name.
pub(super) fn node_executes_through_invoked_closures(
    node: &SyntaxNode,
    function: &SyntaxNode,
) -> bool {
    executes(node, function, MAX_CLOSURE_DEPTH)
}

fn executes(node: &SyntaxNode, function: &SyntaxNode, depth: usize) -> bool {
    node.ancestors()
        .skip(1)
        .take_while(|scope| scope != function)
        .all(|scope| {
            if let Some(closure) = ast::ClosureExpr::cast(scope.clone()) {
                return depth > 0 && closure_is_invoked(&closure, function, depth - 1);
            }
            !ast::Item::can_cast(scope.kind())
                && ast::BlockExpr::cast(scope).is_none_or(|block| block.async_token().is_none())
        })
}

fn closure_is_invoked(closure: &ast::ClosureExpr, function: &SyntaxNode, depth: usize) -> bool {
    let Some(binding) = closure.syntax().parent().and_then(ast::LetStmt::cast) else {
        return false;
    };
    if binding.initializer().as_ref().map(AstNode::syntax) != Some(closure.syntax())
        || binding.let_else().is_some()
    {
        return false;
    }
    let Some(ast::Pat::IdentPat(pattern)) = binding.pat() else {
        return false;
    };
    if pattern.at_token().is_some() {
        return false;
    }
    let Some(name) = pattern.name().map(|name| name.text().to_string()) else {
        return false;
    };
    if bindings_of(function, &name) != 1 {
        return false;
    }
    let Some(block) = binding.syntax().parent() else {
        return false;
    };
    let after = binding.syntax().text_range().end();
    block.descendants().any(|node| {
        node.text_range().start() >= after
            && (direct_call_of(&node, &name) || assertion_spells_call(&node, &name))
            && executes(&node, function, depth)
    })
}

/// How many identifier patterns or named items in `function` spell `name`.
/// Any macro definition or item-position macro counts as unknowable.
fn bindings_of(function: &SyntaxNode, name: &str) -> usize {
    let mut count = 0usize;
    for node in function.descendants() {
        if let Some(pattern) = ast::IdentPat::cast(node.clone()) {
            if pattern.name().is_some_and(|bound| bound.text() == name) {
                count += 1;
            }
        } else if node.kind() == SyntaxKind::MACRO_RULES || node.kind() == SyntaxKind::MACRO_DEF {
            return usize::MAX;
        } else if ast::Item::can_cast(node.kind())
            && ast::AnyHasName::cast(node)
                .and_then(|item| item.name())
                .is_some_and(|bound| bound.text() == name)
        {
            count += 1;
        }
    }
    count
}

fn direct_call_of(node: &SyntaxNode, name: &str) -> bool {
    ast::CallExpr::cast(node.clone()).is_some_and(|call| {
        matches!(call.expr(), Some(ast::Expr::PathExpr(path)) if path.syntax().text() == name)
    })
}

/// A standard assertion macro whose tokens hold `name` directly followed by
/// a parenthesised argument list, not as a field or path segment.
fn assertion_spells_call(node: &SyntaxNode, name: &str) -> bool {
    let Some(call) = ast::MacroCall::cast(node.clone()) else {
        return false;
    };
    let is_assertion = call.path().is_some_and(|path| {
        let text = path.syntax().text().to_string();
        let text = text.trim();
        let text = text
            .strip_prefix("::std::")
            .or_else(|| text.strip_prefix("std::"))
            .or_else(|| text.strip_prefix("::core::"))
            .or_else(|| text.strip_prefix("core::"))
            .unwrap_or(text);
        ASSERTION_MACROS.contains(&text)
    });
    let Some(tokens) = call.token_tree() else {
        return false;
    };
    let tokens: Vec<_> = tokens
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    is_assertion
        && tokens.windows(3).any(|window| {
            let [before, ident, open] = window else {
                return false;
            };
            ident.kind() == SyntaxKind::IDENT
                && ident.text() == name
                && open.kind() == SyntaxKind::L_PAREN
                && !matches!(before.kind(), SyntaxKind::DOT | SyntaxKind::COLON)
        })
}
