//! Assertions a passing test says nothing through (#21834).
//!
//! `ripr check` credits an assertion only on a path it can see run. The repo
//! seam grip also reads branch, loop and closure assertions, because most of
//! them do run. This reader names the ones that certainly do not:
//!
//! - the body of `if false` or `while false`, or the `else` of `if true`;
//! - the body of a `for` over `[]` or over a range with equal literal ends;
//! - after a `return`, `break` or `continue` in the same block, or after a
//!   root statement that always ends the test;
//! - in a closure bound to a name nothing else in the test mentions.
//!
//! It also names an assertion whose panic the test discards: in a closure
//! handed to `catch_unwind` or `thread::spawn` when the result is dropped
//! (`let _ = catch_unwind(..)`, `let _ = thread::spawn(..).join()`).
//!
//! Everything else keeps its credit: a condition ripr cannot evaluate may
//! hold, and a closure handed to another call may run.

use ra_ap_syntax::{
    AstNode, SyntaxNode, TextRange, TextSize,
    ast::{self, HasArgList, HasLoopBody, HasName},
};

/// The part of `function` around `assertion` that never runs, or whose panic
/// the test discards; `None` when the test can fail on the assertion. `exit`
/// is where the test's first unconditional root exit starts.
pub(super) fn unheard_part(
    assertion: &SyntaxNode,
    function: &ast::Fn,
    exit: Option<TextSize>,
) -> Option<TextRange> {
    let end = function.syntax().text_range().end();
    if let Some(exit) = exit
        && assertion.text_range().start() > exit
    {
        return Some(TextRange::new(exit, end));
    }
    let mut child = assertion.clone();
    while let Some(node) = child.parent() {
        if &node == function.syntax() {
            return None;
        }
        if inside_dead_body(&node, &child) || discarded_panic(&node, &child) {
            return Some(child.text_range());
        }
        if follows_a_jump(&child) {
            return Some(TextRange::new(
                child.text_range().start(),
                node.text_range().end(),
            ));
        }
        if uncalled_closure(&node, function) {
            return Some(node.text_range());
        }
        child = node;
    }
    None
}

/// Whether a call outside `part`, and not around it, starts before it on the
/// line where `part` begins: that line holds a call the test does run.
pub(super) fn shares_its_first_line(part: TextRange, function: &ast::Fn, line: TextSize) -> bool {
    function.syntax().descendants().any(|node| {
        let range = node.text_range();
        (ast::CallExpr::can_cast(node.kind())
            || ast::MethodCallExpr::can_cast(node.kind())
            || ast::MacroCall::can_cast(node.kind()))
            && range.start() >= line
            && range.end() <= part.start()
    })
}

fn literal(expression: Option<ast::Expr>, wanted: &str) -> bool {
    match expression {
        Some(ast::Expr::ParenExpr(inner)) => literal(inner.expr(), wanted),
        Some(other) => other.syntax().text() == wanted,
        None => false,
    }
}

/// `child` is a body of `node` that no run enters.
fn inside_dead_body(node: &SyntaxNode, child: &SyntaxNode) -> bool {
    let is = |part: Option<ast::BlockExpr>| part.is_some_and(|part| part.syntax() == child);
    if let Some(branch) = ast::IfExpr::cast(node.clone()) {
        if is(branch.then_branch()) {
            return literal(branch.condition(), "false");
        }
        return literal(branch.condition(), "true")
            && branch.else_branch().is_some_and(|other| match other {
                ast::ElseBranch::Block(block) => block.syntax() == child,
                ast::ElseBranch::IfExpr(nested) => nested.syntax() == child,
            });
    }
    if let Some(repeat) = ast::WhileExpr::cast(node.clone()) {
        return is(repeat.loop_body()) && literal(repeat.condition(), "false");
    }
    if let Some(repeat) = ast::ForExpr::cast(node.clone()) {
        return is(repeat.loop_body()) && repeat.iterable().is_some_and(|over| is_empty(&over));
    }
    false
}

/// `[]`, or an exclusive range whose ends are the same literal.
fn is_empty(iterable: &ast::Expr) -> bool {
    match iterable {
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|inner| is_empty(&inner)),
        ast::Expr::ArrayExpr(array) => {
            array.semicolon_token().is_none() && array.exprs().next().is_none()
        }
        ast::Expr::RangeExpr(range) => {
            let ends: Vec<ast::Expr> = range
                .syntax()
                .children()
                .filter_map(ast::Expr::cast)
                .collect();
            matches!(
                ends.as_slice(),
                [ast::Expr::Literal(start), ast::Expr::Literal(end)]
                    if start.syntax().text() == end.syntax().text()
            ) && range
                .syntax()
                .children_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| token.text() == "..")
        }
        _ => false,
    }
}

/// An earlier statement of the same block leaves it on every run.
fn follows_a_jump(statement: &SyntaxNode) -> bool {
    if !statement
        .parent()
        .is_some_and(|block| ast::StmtList::can_cast(block.kind()))
    {
        return false;
    }
    std::iter::successors(statement.prev_sibling(), SyntaxNode::prev_sibling)
        .filter_map(ast::ExprStmt::cast)
        .filter_map(|earlier| earlier.expr())
        .any(|earlier| {
            matches!(
                earlier,
                ast::Expr::ReturnExpr(_) | ast::Expr::BreakExpr(_) | ast::Expr::ContinueExpr(_)
            )
        })
}

/// `let name = |..| ..;` where no other token of the test spells `name`.
fn uncalled_closure(node: &SyntaxNode, function: &ast::Fn) -> bool {
    let Some(binding) = ast::ClosureExpr::cast(node.clone())
        .and_then(|closure| closure.syntax().parent())
        .and_then(ast::LetStmt::cast)
    else {
        return false;
    };
    match binding.pat() {
        Some(ast::Pat::WildcardPat(_)) => true,
        Some(ast::Pat::IdentPat(name)) => name.name().is_some_and(|name| {
            let spelled = |text: &str| text.trim_start_matches("r#").to_string();
            let wanted = spelled(name.text());
            // Tokens, not paths: a macro argument may name the closure, and
            // a format string may capture it.
            let mentions = function
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| !token.kind().is_trivia())
                .filter(|token| {
                    spelled(token.text()) == wanted
                        || (token.kind() == ra_ap_syntax::SyntaxKind::STRING
                            && token.text().contains(&wanted))
                })
                .count();
            mentions == 1
        }),
        _ => false,
    }
}

/// `child` is an argument of a `catch_unwind` or `thread::spawn` call whose
/// result, or whose joined result, the test drops.
fn discarded_panic(node: &SyntaxNode, child: &SyntaxNode) -> bool {
    let Some(call) = ast::CallExpr::cast(node.clone()) else {
        return false;
    };
    if call.arg_list().is_none_or(|list| list.syntax() != child) {
        return false;
    }
    let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
        return false;
    };
    let path: String = callee
        .syntax()
        .text()
        .to_string()
        .split_whitespace()
        .collect();
    let caught = path == "catch_unwind" || path.ends_with("::catch_unwind");
    let spawned = path == "thread::spawn" || path.ends_with("::thread::spawn");
    if !caught && !spawned {
        return false;
    }
    let mut result = call.syntax().clone();
    if spawned
        && let Some(join) = result
            .parent()
            .and_then(ast::MethodCallExpr::cast)
            .filter(|join| join.name_ref().is_some_and(|name| name.text() == "join"))
    {
        result = join.syntax().clone();
    }
    result.parent().is_some_and(|statement| {
        ast::ExprStmt::can_cast(statement.kind())
            || ast::LetStmt::cast(statement)
                .is_some_and(|binding| matches!(binding.pat(), Some(ast::Pat::WildcardPat(_))))
    })
}
