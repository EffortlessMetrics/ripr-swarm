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
//! A closure handed to a callee by name (`run(check)`), one returned or
//! stored, a shadowed name and an unparsed macro invocation all stay
//! unexecuted, so the existing refusal holds. A closure written inline as a
//! call argument runs only when the caller's `callee_runs` probe says the
//! callee invokes it ([`super::callback_closure`]); `v.iter().all(|m| ..)`
//! has no such callee. A closure parameter is typed by its annotation or by
//! that same callee's bound, and a captured binding by the `let` visible
//! around the closure.

use ra_ap_syntax::ast::HasName;
use ra_ap_syntax::{AstNode, NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken, ast};

/// Invoked closures nest at most this deep before the walk gives up.
const MAX_CLOSURE_DEPTH: usize = 4;

/// The standard assertion macros and how many leading arguments each always
/// evaluates; the rest are the failure message's format arguments.
const ASSERTION_MACROS: &[(&str, usize)] = &[
    ("assert", 1),
    ("assert_eq", 2),
    ("assert_ne", 2),
    ("debug_assert", 1),
    ("debug_assert_eq", 2),
    ("debug_assert_ne", 2),
];

/// Whether the callee of the call a closure is an inline argument of
/// invokes that argument.
pub(super) type CalleeRuns<'a> = &'a dyn Fn(&ast::ClosureExpr) -> bool;

/// [`super::node_executes_in`] that also runs through a closure the
/// function binds by `let` and then calls by name, and through a closure
/// passed inline to a call that executes and whose callee `callee_runs` it.
pub(super) fn node_executes_through_invoked_closures(
    node: &SyntaxNode,
    function: &SyntaxNode,
    callee_runs: CalleeRuns<'_>,
    file_for_block_on: Option<&SyntaxNode>,
) -> bool {
    executes(
        node,
        function,
        MAX_CLOSURE_DEPTH,
        callee_runs,
        file_for_block_on,
    )
}

fn executes(
    node: &SyntaxNode,
    function: &SyntaxNode,
    depth: usize,
    callee_runs: CalleeRuns<'_>,
    file_for_block_on: Option<&SyntaxNode>,
) -> bool {
    node.ancestors()
        .skip(1)
        .take_while(|scope| scope != function)
        .all(|scope| {
            if let Some(closure) = ast::ClosureExpr::cast(scope.clone()) {
                return depth > 0
                    && (closure_is_invoked(
                        &closure,
                        function,
                        depth - 1,
                        callee_runs,
                        file_for_block_on,
                    ) || closure_is_run_by_callee(
                        &closure,
                        function,
                        depth - 1,
                        callee_runs,
                        file_for_block_on,
                    ));
            }
            if ast::Item::can_cast(scope.kind()) {
                return false;
            }
            if let Some(block) = ast::BlockExpr::cast(scope)
                && block.async_token().is_some()
            {
                return ast::Fn::cast(function.clone()).is_some_and(|body| {
                    if let Some(file) = file_for_block_on {
                        crate::analysis::syntax::block_expr_scope_executes(&block, &body, file)
                    } else if let Some(file) = function.ancestors().last() {
                        crate::analysis::syntax::block_expr_scope_executes(&block, &body, &file)
                    } else {
                        false
                    }
                });
            }
            true
        })
}

/// The closure is a direct argument of a call (`with(1, |m| ..)`,
/// `value.with(|m| ..)`) that itself executes, and the callee invokes it.
fn closure_is_run_by_callee(
    closure: &ast::ClosureExpr,
    function: &SyntaxNode,
    depth: usize,
    callee_runs: CalleeRuns<'_>,
    file_for_block_on: Option<&SyntaxNode>,
) -> bool {
    let Some(call) = closure
        .syntax()
        .parent()
        .filter(|arguments| ast::ArgList::can_cast(arguments.kind()))
        .and_then(|arguments| arguments.parent())
    else {
        return false;
    };
    // The call's own position decides first: the probe reads declarations.
    executes(&call, function, depth, callee_runs, file_for_block_on) && callee_runs(closure)
}

fn closure_is_invoked(
    closure: &ast::ClosureExpr,
    function: &SyntaxNode,
    depth: usize,
    callee_runs: CalleeRuns<'_>,
    file_for_block_on: Option<&SyntaxNode>,
) -> bool {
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
            && executes(&node, function, depth, callee_runs, file_for_block_on)
    })
}

/// How many identifier patterns or named items in `function` spell `name`.
/// Any macro definition or item-position macro counts as unknowable.
pub(super) fn bindings_of(function: &SyntaxNode, name: &str) -> usize {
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

/// A standard assertion macro one of whose asserted operands holds `name`
/// directly followed by a parenthesised argument list, not as a field or path
/// segment.
///
/// Only the operands the macro always evaluates count: the first for
/// `assert!`, the first two for `assert_eq!`/`assert_ne!`. The format-message
/// arguments after them run only when the assertion fails. An operand that
/// is not plain (see [`operand_calls`]) may skip the call
/// (`Some(1).unwrap_or_else(|| check())`, `{ while false { check(); } 1 }`),
/// so it counts nothing.
fn assertion_spells_call(node: &SyntaxNode, name: &str) -> bool {
    let Some(call) = ast::MacroCall::cast(node.clone()) else {
        return false;
    };
    let operands = call.path().and_then(|path| {
        let text = path.syntax().text().to_string();
        let text = text.trim();
        let text = text
            .strip_prefix("::std::")
            .or_else(|| text.strip_prefix("std::"))
            .or_else(|| text.strip_prefix("::core::"))
            .or_else(|| text.strip_prefix("core::"))
            .unwrap_or(text);
        ASSERTION_MACROS
            .iter()
            .find(|(macro_name, _)| *macro_name == text)
            .map(|(_, operands)| *operands)
    });
    let (Some(operands), Some(tokens)) = (operands, call.token_tree()) else {
        return false;
    };
    asserted_operands(tokens.syntax(), operands)
        .iter()
        .any(|operand| operand_calls(operand, name))
}

/// The non-trivia tokens of the first `count` top-level comma-separated
/// arguments of a macro's token tree, each argument's tokens in order.
fn asserted_operands(tree: &SyntaxNode, count: usize) -> Vec<Vec<SyntaxToken>> {
    let mut operands = vec![Vec::new()];
    let children: Vec<_> = tree.children_with_tokens().collect();
    // The outer tree's first and last tokens are its own delimiters.
    let inner = children
        .get(1..children.len().saturating_sub(1))
        .unwrap_or(&[]);
    for element in inner {
        match element {
            NodeOrToken::Token(token) if token.kind() == SyntaxKind::COMMA => {
                if operands.len() == count {
                    break;
                }
                operands.push(Vec::new());
            }
            NodeOrToken::Token(token) => {
                if !token.kind().is_trivia()
                    && let Some(operand) = operands.last_mut()
                {
                    operand.push(token.clone());
                }
            }
            NodeOrToken::Node(subtree) => {
                if let Some(operand) = operands.last_mut() {
                    operand.extend(
                        subtree
                            .descendants_with_tokens()
                            .filter_map(NodeOrToken::into_token)
                            .filter(|token| !token.kind().is_trivia()),
                    );
                }
            }
        }
    }
    operands
}

/// Keywords an asserted operand may hold and still run every call it spells.
/// Any other keyword (`while`, `for`, `loop`, `async`, `let`, `return`,
/// `break`, `unsafe`, `if`, `match`, ..) may leave a call unrun, or is not
/// read here, so the operand counts nothing.
const PLAIN_KEYWORDS: &[&str] = &["true", "false", "as", "self", "Self", "crate", "super"];

/// Every Rust keyword, strict, reserved and weak, as the tokens spell it.
const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "safe", "self", "Self", "static", "struct", "super", "trait", "true", "try", "type",
    "typeof", "union", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// The operand spells `name(` and is plain enough that the call runs
/// whenever the assertion does. The tokens are not parsed, so the test
/// fails closed: a block or statement (`{`, `;`), an attribute (`#`), a
/// closure or short-circuit (`|`, `||`, `&&`), an early return (`?`), a
/// nested macro call (`!` before a delimiter) or a keyword other than
/// [`PLAIN_KEYWORDS`] makes the operand count nothing.
fn operand_calls(tokens: &[SyntaxToken], name: &str) -> bool {
    let conditional = tokens.iter().any(|token| {
        matches!(
            token.kind(),
            SyntaxKind::PIPE
                | SyntaxKind::PIPE2
                | SyntaxKind::AMP2
                | SyntaxKind::L_CURLY
                | SyntaxKind::SEMICOLON
                | SyntaxKind::POUND
                | SyntaxKind::QUESTION
        ) || (KEYWORDS.contains(&token.text()) && !PLAIN_KEYWORDS.contains(&token.text()))
    }) || tokens.windows(2).any(|pair| {
        // A token tree keeps `&&` as two adjacent `&`; `& &x` is two borrows.
        let [first, second] = pair else {
            return false;
        };
        (first.kind() == SyntaxKind::AMP
            && second.kind() == SyntaxKind::AMP
            && first.text_range().end() == second.text_range().start())
            // A nested macro call (`stringify!(check())`) may never run its
            // tokens; `!check()` negation is followed by the name instead.
            || (first.kind() == SyntaxKind::BANG
                && matches!(
                    second.kind(),
                    SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_CURLY
                ))
    });
    !conditional
        && tokens.windows(2).enumerate().any(|(at, pair)| {
            let [ident, open] = pair else {
                return false;
            };
            let after_member = at
                .checked_sub(1)
                .and_then(|before| tokens.get(before))
                .is_some_and(|before| matches!(before.kind(), SyntaxKind::DOT | SyntaxKind::COLON));
            ident.kind() == SyntaxKind::IDENT
                && ident.text() == name
                && open.kind() == SyntaxKind::L_PAREN
                && !after_member
        })
}
