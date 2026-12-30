//! Whether an opaque macro call shows an exit in text ripr can read (#20465).
//!
//! The assertion context scan refuses a test that calls a macro ripr does not
//! expand, because a hidden `return` or `?` could skip the assertion. When the
//! call's own operands or a definition of the name in the same file spell such
//! an exit, the refusal is evidence of a gap. When nothing readable does, it
//! is only a limit of ripr's reading.

use ra_ap_syntax::ast::{self, HasName};
use ra_ap_syntax::{AstNode, SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken};
use std::collections::BTreeSet;

/// Whether the call itself can be seen to keep an assertion from running: an
/// exit in its operands, an assertion there, which the macro may discard, a
/// panicking macro, which ends the test on both versions, or another crate's
/// macro named like a standard assertion, which may compare nothing.
pub(super) fn call_shows_an_exit(call: &ast::MacroCall) -> bool {
    call.path().is_none_or(|path| {
        let path = path.syntax().text().to_string();
        let name = last_segment(&path);
        is_panicking(name)
            || is_standard_assertion_name(name)
            || call
                .token_tree()
                .is_some_and(|tree| spells_an_exit(tree.syntax()) || holds_an_assertion(&tree))
    })
}

/// Every macro a file defines, anywhere, with an exit in its text.
pub(super) fn macros_defined_with_an_exit(root: &SyntaxNode) -> BTreeSet<String> {
    root.descendants()
        .filter_map(|node| {
            let name = ast::MacroRules::cast(node.clone())
                .and_then(|item| item.name())
                .or_else(|| ast::MacroDef::cast(node.clone()).and_then(|item| item.name()))?;
            spells_an_exit(&node).then(|| name.text().to_string())
        })
        .collect()
}

thread_local! {
    /// The last file asked about and its macros with an exit. Holding the root
    /// keeps that one tree alive until the thread reads another file.
    static EXITING_MACROS: std::cell::RefCell<Option<(SyntaxNode, BTreeSet<String>)>> =
        const { std::cell::RefCell::new(None) };
}

/// Whether the file around `node` defines the macro `name` with an exit in its
/// text. The file is read once, however many of its functions ask.
pub(super) fn file_defines_with_an_exit(node: &SyntaxNode, name: &str) -> bool {
    let root = node.ancestors().last().unwrap_or_else(|| node.clone());
    EXITING_MACROS.with(|memo| {
        let mut memo = memo.borrow_mut();
        if memo.as_ref().is_none_or(|(read, _)| *read != root) {
            *memo = Some((root.clone(), macros_defined_with_an_exit(&root)));
        }
        memo.as_ref()
            .is_some_and(|(_, macros)| macros.contains(name))
    })
}

pub(super) fn last_segment(path: &str) -> &str {
    path.rsplit("::").next().map_or(path, str::trim)
}

fn holds_an_assertion(tree: &ast::TokenTree) -> bool {
    super::nested_invocations(&super::operand_tokens(tree))
        .any(|(name, _)| name.starts_with("assert") || name.starts_with("debug_assert"))
}

fn is_standard_assertion_name(name: &str) -> bool {
    matches!(
        name.trim_start_matches("r#"),
        "assert"
            | "assert_eq"
            | "assert_ne"
            | "debug_assert"
            | "debug_assert_eq"
            | "debug_assert_ne"
    )
}

fn is_panicking(name: &str) -> bool {
    matches!(name, "panic" | "todo" | "unimplemented" | "unreachable")
}

fn spells_an_exit(node: &SyntaxNode) -> bool {
    node.descendants_with_tokens()
        .filter_map(SyntaxElement::into_token)
        .any(|token| match token.text() {
            "return" | "break" | "continue" | "yield" | "exit" | "abort" => true,
            "?" => !is_optional_repetition(&token),
            name => is_panicking(name),
        })
}

/// The `?` of a `$(..)?` matcher or transcriber repetition, not a `Try`
/// operator.
fn is_optional_repetition(question: &SyntaxToken) -> bool {
    let before = |element: SyntaxElement| {
        std::iter::successors(element.prev_sibling_or_token(), |element| {
            element.prev_sibling_or_token()
        })
        .find(|element| {
            !element
                .as_token()
                .is_some_and(|token| token.kind().is_trivia())
        })
    };
    before(question.clone().into())
        .filter(|element| ast::TokenTree::can_cast(element.kind()))
        .and_then(before)
        .is_some_and(|element| element.kind() == SyntaxKind::DOLLAR)
}
