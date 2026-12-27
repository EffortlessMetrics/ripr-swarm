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
//! (`let _ = catch_unwind(..)`, `let _ = thread::spawn(..).join()`). A closure
//! that shares a name with the code after the call is left alone: a channel, a
//! flag or a value it writes can make the test fail without its assertion.
//!
//! Everything else keeps its credit: a condition ripr cannot evaluate may
//! hold, a statement with an attribute (`#[cfg(windows)] return;`) may not be
//! there, and a closure handed to another call may run.

use super::{UseBinding, UseLeaf, flatten_use_tree};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken, TextRange, TextSize,
    ast::{self, HasArgList, HasLoopBody, HasName},
};
use std::collections::BTreeSet;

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
        && !assertion
            .ancestors()
            .take_while(|node| node != function.syntax())
            .any(|node| ast::Fn::can_cast(node.kind()))
        && !may_be_compiled_out(exit, function)
    {
        return Some(TextRange::new(exit, end));
    }
    let mut child = assertion.clone();
    while let Some(node) = child.parent() {
        // A function written inside the test runs where it is called, not
        // where it stands.
        if &node == function.syntax() || ast::Fn::can_cast(node.kind()) {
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

/// Whether an attribute stands on the statement at `exit` or on a block
/// around it: `#[cfg(windows)] return;` ends no test elsewhere.
fn may_be_compiled_out(exit: TextSize, function: &ast::Fn) -> bool {
    function
        .syntax()
        .token_at_offset(exit)
        .right_biased()
        .is_some_and(|token| {
            token
                .parent_ancestors()
                .take_while(|node| node != function.syntax())
                .any(|node| has_attribute(&node))
        })
}

fn has_attribute(node: &SyntaxNode) -> bool {
    node.children()
        .any(|child| ast::Attr::can_cast(child.kind()))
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
        .filter(|earlier| !has_attribute(earlier.syntax()))
        .filter_map(|earlier| earlier.expr())
        .filter(|earlier| !has_attribute(earlier.syntax()))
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
    let Some(root) = node.ancestors().last() else {
        return false;
    };
    let callee = callee.syntax().text().to_string();
    let caught = names_std_function(&callee, ["std", "panic", "catch_unwind"], &root);
    let spawned = names_std_function(&callee, ["std", "thread", "spawn"], &root);
    if (!caught && !spawned) || work_is_used_later(&call) {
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

/// Whether `callee` is the standard library function at `wanted`, written in
/// full or through an import of the file at `root`. The project's own
/// `catch_unwind` or `thread::spawn` may pass a panic on.
fn names_std_function(callee: &str, wanted: [&str; 3], root: &SyntaxNode) -> bool {
    let segments: Vec<&str> = callee
        .split("::")
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect();
    let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
        return false;
    };
    if last != &wanted[2] {
        return false;
    }
    if segments == wanted {
        return true;
    }
    let declared_here = root.descendants().any(|node| {
        ast::Fn::cast(node.clone())
            .and_then(|item| item.name())
            .or_else(|| ast::Module::cast(node).and_then(|item| item.name()))
            .is_some_and(|name| name.text() == *first)
    });
    if declared_here {
        return false;
    }
    let mut leaves: Vec<UseLeaf> = Vec::new();
    for tree in root
        .descendants()
        .filter_map(ast::Use::cast)
        .filter_map(|item| item.use_tree())
    {
        flatten_use_tree(&tree, &[], &mut leaves);
    }
    leaves
        .iter()
        .filter(|leaf| matches!(&leaf.binding, UseBinding::Name(name) if name == first))
        .any(|leaf| {
            leaf.path
                .iter()
                .map(String::as_str)
                .filter(|segment| *segment != "self")
                .chain(segments.iter().skip(1).copied())
                .eq(wanted)
        })
}

/// Whether the closure handed to `call` shares a name with the code that runs
/// after the call: a channel it sends on, a flag or a value it writes. The
/// names one `let` binds (`let (tx, rx) = channel()`), and the names its value
/// is made from (`let flag = Arc::clone(&done)`), stand for each other. A
/// panic hook the test sets hears every panic.
fn work_is_used_later(call: &ast::CallExpr) -> bool {
    let (Some(arguments), Some(function)) = (
        call.arg_list(),
        call.syntax().ancestors().filter_map(ast::Fn::cast).last(),
    ) else {
        return true;
    };
    let mut shared = value_names(arguments.syntax());
    for local in arguments
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
        .filter_map(|binding| binding.pat())
    {
        for name in value_names(local.syntax()) {
            shared.remove(&name);
        }
    }
    let range = call.syntax().text_range();
    let bindings: Vec<BTreeSet<String>> = function
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
        .filter(|binding| binding.syntax().text_range().end() <= range.start())
        .map(|binding| value_names(binding.syntax()))
        .collect();
    for names in bindings.iter().rev() {
        if !names.is_disjoint(&shared) {
            shared.extend(names.iter().cloned());
        }
    }
    // In a loop the code before the call runs after it as well.
    let after = call
        .syntax()
        .ancestors()
        .take_while(|node| node != function.syntax())
        .filter(|node| {
            ast::ForExpr::can_cast(node.kind())
                || ast::WhileExpr::can_cast(node.kind())
                || ast::LoopExpr::can_cast(node.kind())
        })
        .last()
        .map_or(range.end(), |repeat| repeat.text_range().start());
    let later: BTreeSet<String> = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.text_range().start() >= after)
        .filter(|token| !range.contains_range(token.text_range()))
        .filter_map(|token| value_name(&token))
        .collect();
    !shared.is_disjoint(&later) || function.syntax().text().to_string().contains("set_hook")
}

fn value_names(node: &SyntaxNode) -> BTreeSet<String> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter_map(|token| value_name(&token))
        .collect()
}

/// The name `token` spells when it can stand for a value: not a method, a
/// field, a path segment, a macro or a called function.
fn value_name(token: &SyntaxToken) -> Option<String> {
    if token.kind() != SyntaxKind::IDENT {
        return None;
    }
    let beside = |token: &SyntaxToken, step: fn(&SyntaxToken) -> Option<SyntaxToken>| {
        std::iter::successors(step(token), step).find(|token| !token.kind().is_trivia())
    };
    let next = beside(token, SyntaxToken::next_token);
    // A macro argument spells `::` as two `:` tokens.
    let path_goes_on = next.as_ref().is_some_and(|next| {
        next.text() == ":" && next.next_token().is_some_and(|after| after.text() == ":")
    });
    let part_of_a_path = path_goes_on
        || next.is_some_and(|next| matches!(next.text(), "(" | "!" | "::"))
        || beside(token, SyntaxToken::prev_token)
            .is_some_and(|before| matches!(before.text(), "." | "::"));
    (!part_of_a_path).then(|| token.text().trim_start_matches("r#").to_string())
}
