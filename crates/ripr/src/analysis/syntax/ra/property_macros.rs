//! Property-macro syntax is a limitation witness, never executable evidence.
//!
//! The name alone cannot establish a macro's expansion: local no-op macros
//! can use the same spelling as proptest and QuickCheck. Keep their bodies
//! opaque and collect only lexical identifier mentions from the existing
//! parse. No file-sized overlay, second parse, functions or tests are created.

use super::LineIndex;
use crate::analysis::facts::UnresolvedPropertyMacroFact;
use crate::analysis::facts::cfg_predicates::attribute_test_build_availability;
use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, Direction, SourceFile, SyntaxKind, SyntaxNode, SyntaxToken};
use std::collections::BTreeSet;

pub(super) fn unresolved_property_macros(
    source: &SourceFile,
    lines: &LineIndex,
) -> Vec<UnresolvedPropertyMacroFact> {
    let wrappers = macro_definitions(source);
    source
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter_map(|call| {
            // A template inside another opaque token tree is not an invocation.
            if call
                .syntax()
                .ancestors()
                .skip(1)
                .any(|node| node.kind() == SyntaxKind::TOKEN_TREE)
            {
                return None;
            }
            let path = call.path()?;
            let leaf = path.segment()?.name_ref()?;
            if !is_property_macro(leaf.text())
                && !(path.qualifier().is_none() && forwards_to_a_property_macro(&call, &wrappers))
            {
                return None;
            }
            let name = path
                .syntax()
                .text()
                .to_string()
                .replace([' ', '\t', '\n'], "");
            let tree = call.token_tree()?;
            let line = lines.line(call.syntax().text_range().start());
            // Read identifier tokens already owned by the first parse. Do not
            // clone the token-tree source or construct affirmative CallFacts:
            // repeated calls on one long line would duplicate that whole line.
            let tokens: Vec<_> = tree
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| !token.kind().is_trivia())
                .collect();
            let kinds: Vec<_> = tokens.iter().map(|token| token.kind()).collect();
            let binding = binding_positions(&kinds);
            let mut mentioned = BTreeSet::new();
            let mut referenced = BTreeSet::new();
            for (position, token) in tokens.iter().enumerate() {
                if token.kind() != SyntaxKind::IDENT {
                    continue;
                }
                let text = token.text().trim_start_matches("r#");
                mentioned.insert(text);
                if !binding[position] {
                    referenced.insert(text);
                }
            }
            let binding_only_identifiers = mentioned
                .difference(&referenced)
                .map(|text| (*text).to_string())
                .collect();
            let mentioned_identifiers = mentioned.into_iter().map(str::to_string).collect();
            Some(UnresolvedPropertyMacroFact {
                name,
                line,
                mentioned_identifiers,
                binding_only_identifiers,
            })
        })
        .collect()
}

fn is_property_macro(name: &str) -> bool {
    matches!(
        name,
        "proptest" | "quickcheck" | "prop_assert" | "prop_assert_eq" | "prop_assert_ne"
    )
}

/// The file's own `macro_rules!`, in source order.
fn macro_definitions(source: &SourceFile) -> Vec<ast::MacroRules> {
    source
        .syntax()
        .descendants()
        .filter_map(ast::MacroRules::cast)
        .collect()
}

/// Whether `call` runs a macro of its own file that hands its input to
/// `proptest!` or `quickcheck!`, such as indexmap's `quickcheck_limit!`
/// (#21352). Its input is then as opaque as the property macro's. The last
/// definition in textual scope decides, unless a `cfg` may remove it or the call.
fn forwards_to_a_property_macro(call: &ast::MacroCall, definitions: &[ast::MacroRules]) -> bool {
    let leaf = call.path().and_then(|path| path.segment()?.name_ref());
    let (Some(leaf), Some(input)) = (leaf, call.token_tree()) else {
        return false;
    };
    let plain = |text: &str| text.trim_start_matches("r#").to_string();
    let start = call.syntax().text_range().start();
    let holds = |scope: SyntaxNode| {
        let macro_use = |attr: ast::Attr| attr.syntax().text() == "#[macro_use]";
        call.syntax().ancestors().any(|outer| outer == scope)
            || ast::Module::cast(scope).is_some_and(|module| module.attrs().any(macro_use))
    };
    let in_scope = definitions.iter().rfind(|rules| {
        rules
            .name()
            .is_some_and(|name| plain(name.text()) == plain(leaf.text()))
            && rules.syntax().text_range().end() <= start
            && rules
                .syntax()
                .ancestors()
                .filter(|node| matches!(node.kind(), SyntaxKind::MODULE | SyntaxKind::STMT_LIST))
                .all(holds)
    });
    let built = |attr: ast::Attr| {
        attribute_test_build_availability(&attr.syntax().text().to_string()) == Some(true)
    };
    in_scope.is_some_and(|rules| {
        let around = call.syntax().ancestors();
        rules.attrs().all(built)
            && around
                .filter_map(ast::AnyHasAttrs::cast)
                .all(|outer| outer.attrs().all(built))
            && definition_forwards(rules, &tokens_within(&input))
    })
}

/// Whether the arm that `input` matches hands it on. Where ripr can't tell
/// which arm that is, every one it may be must.
fn definition_forwards(rules: &ast::MacroRules, input: &[SyntaxToken]) -> bool {
    let body = rules.token_tree();
    let trees: Vec<_> = body
        .iter()
        .flat_map(|body| body.syntax().children())
        .filter_map(ast::TokenTree::cast)
        .collect();
    let mut decided = false;
    for arm in trees.as_chunks::<2>().0 {
        let pattern = tokens_within(&arm[0]);
        let matched = arm_match(&pattern, input);
        if matched == Some(false) {
            continue;
        }
        decided = arm_forwards(&pattern, &arm[1]);
        if !decided || matched == Some(true) {
            break;
        }
    }
    decided
}

/// Whether `input` matches an arm's `pattern`, or `None` when its fragments
/// would have to be parsed to know.
fn arm_match(pattern: &[SyntaxToken], input: &[SyntaxToken]) -> Option<bool> {
    let texts = |tokens: &[SyntaxToken]| -> Vec<String> {
        tokens
            .iter()
            .map(|token| token.text().to_string())
            .collect()
    };
    let (pattern, input) = (texts(pattern), texts(input));
    let literal = pattern.iter().position(|token| token == "$");
    let (start, rest) = pattern.split_at(literal.unwrap_or(pattern.len()));
    if !input.starts_with(start) || (rest.is_empty() && input != start) {
        return Some(false);
    }
    // `$($name:tt)*` takes any input.
    let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
    matches!(
        rest.as_slice(),
        [] | ["$", "(", "$", _, ":", "tt", ")", "*"]
    )
    .then_some(true)
}

/// Whether an arm writes `proptest!` or `quickcheck!` around every fragment of
/// its pattern. A property macro that a `cfg` may remove, or that sits in an
/// attribute or in the input of another macro (`stringify!`), may never run.
fn arm_forwards(pattern: &[SyntaxToken], transcriber: &ast::TokenTree) -> bool {
    let conditional = |token: SyntaxToken| matches!(token.text(), "cfg" | "cfg_attr" | "cfg_if");
    if tokens_within(transcriber).into_iter().any(conditional) {
        return false;
    }
    let opaque = |tree: &SyntaxNode| match tokens_before(tree).as_slice() {
        [bang, name, ..] if bang.text() == "!" => !is_property_macro(name.text()),
        // `macro_rules! name { .. }`
        [_, bang] if bang.text() == "!" => true,
        [last, ..] => last.text() == "#",
        [] => false,
    };
    let mut handed_on: BTreeSet<String> = BTreeSet::new();
    let trees = transcriber.syntax().descendants();
    for tree in trees.filter_map(ast::TokenTree::cast) {
        if let [bang, name] = tokens_before(tree.syntax()).as_slice()
            && bang.kind() == SyntaxKind::BANG
            && matches!(name.text(), "proptest" | "quickcheck")
            && !tree
                .syntax()
                .ancestors()
                .take_while(|outer| outer != transcriber.syntax())
                .any(|outer| opaque(&outer))
        {
            let tokens = tokens_within(&tree);
            let used = tokens.windows(2).filter(|pair| pair[0].text() == "$");
            handed_on.extend(used.map(|pair| pair[1].text().to_string()));
        }
    }
    let mut fragments = pattern
        .windows(3)
        .filter(|part| part[0].text() == "$" && part[2].text() == ":")
        .map(|part| part[1].text())
        .peekable();
    fragments.peek().is_some() && fragments.all(|name| handed_on.contains(name))
}

/// The two tokens right before a token tree, the nearest first.
fn tokens_before(tree: &SyntaxNode) -> Vec<SyntaxToken> {
    tree.siblings_with_tokens(Direction::Prev)
        .skip(1)
        .filter(|element| !element.kind().is_trivia())
        .map_while(|element| element.into_token())
        .take(2)
        .collect()
}

/// The tokens between a token tree's own delimiters.
fn tokens_within(tree: &ast::TokenTree) -> Vec<SyntaxToken> {
    let mut tokens: Vec<_> = tree
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    tokens.pop();
    tokens.drain(..1.min(tokens.len()));
    tokens
}

/// Marks token positions that only declare a name inside the opaque body:
/// the identifier after `fn`, and each parameter binding of that signature
/// (`x: T` for QuickCheck, `x in strategy` for proptest, with `mut`/`ref`).
/// Such a token names the property or its input, never a callee, so it
/// cannot bind a provider failure to a same-named production owner.
fn binding_positions(kinds: &[SyntaxKind]) -> Vec<bool> {
    let mut binding = vec![false; kinds.len()];
    let mut cursor = 0;
    while cursor < kinds.len() {
        if kinds[cursor] != SyntaxKind::FN_KW {
            cursor += 1;
            continue;
        }
        cursor += 1;
        if kinds.get(cursor) != Some(&SyntaxKind::IDENT) {
            continue;
        }
        binding[cursor] = true;
        cursor += 1;
        // Generic parameters may precede the parameter list; a body or item
        // end before any `(` means there is no signature to read.
        while cursor < kinds.len()
            && !matches!(
                kinds[cursor],
                SyntaxKind::L_PAREN | SyntaxKind::L_CURLY | SyntaxKind::SEMICOLON
            )
        {
            cursor += 1;
        }
        if kinds.get(cursor) != Some(&SyntaxKind::L_PAREN) {
            continue;
        }
        cursor += 1;
        let mut depth = 1usize;
        let mut segment_start = true;
        while cursor < kinds.len() && depth > 0 {
            match kinds[cursor] {
                SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_CURLY => depth += 1,
                SyntaxKind::R_PAREN | SyntaxKind::R_BRACK | SyntaxKind::R_CURLY => depth -= 1,
                SyntaxKind::COMMA if depth == 1 => {
                    segment_start = true;
                    cursor += 1;
                    continue;
                }
                SyntaxKind::MUT_KW | SyntaxKind::REF_KW if depth == 1 && segment_start => {
                    cursor += 1;
                    continue;
                }
                SyntaxKind::IDENT if depth == 1 && segment_start => {
                    let next = kinds.get(cursor + 1);
                    let single_colon = next == Some(&SyntaxKind::COLON)
                        && kinds.get(cursor + 2) != Some(&SyntaxKind::COLON);
                    if next == Some(&SyntaxKind::IN_KW) || single_colon {
                        binding[cursor] = true;
                    }
                }
                _ => {}
            }
            segment_start = false;
            cursor += 1;
        }
    }
    binding
}

#[cfg(test)]
mod tests;
