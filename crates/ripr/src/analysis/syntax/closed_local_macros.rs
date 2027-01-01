//! Macros whose expansion cannot call an unnamed function (#17339).
//!
//! A test that invokes a macro ripr does not know may run code its text does
//! not show, so a function no test names stays "maybe reached" while such a
//! test sits beside it. A `macro_rules!` in the test's own file hides
//! nothing: rustc builds a call from tokens, and those tokens are all in the
//! file, in the definition or in the invocation. A function named nowhere
//! outside its own definition is therefore not called by it either.
//!
//! That argument needs the whole expansion in view, so this names a macro
//! only when:
//!
//! - it is the only macro of its name in the file, sits at item position with
//!   no attribute and no gate but an enclosing `#[cfg(test)]` module, and no
//!   `use` in the file imports its name;
//! - every invocation in the file follows the definition inside its scope;
//! - its definition carries no attribute (a proc macro can invent a name) and
//!   invokes only transparent macros and other macros named here, each by its
//!   bare name (`paste!`, `$callback!(..)` and `helper::check!(..)` refuse);
//! - nothing in the file can bring in or redefine a macro unseen: no
//!   `include!`, no `macro_use`, no raw identifier, no out-of-line `mod`.
//!
//! [`closed_visible_macros`] applies the same rules to the definitions the
//! file sees from its crate's other files (#21279). Those tokens are in the
//! workspace too, and an unqualified call looks in textual scope before any
//! `use`, so the definition the resolver found is the one that runs.

use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken};
use std::collections::{BTreeMap, BTreeSet};

use super::local_test_macros::{code_tokens, imported_names, is_item_position, local_macro_names};
use super::macro_scope::{ImportedMacros, splice_imported_macros};
use super::nesting::parse_clean_source_file;
use super::owner_pin::supported_item_context;
use super::run_memo::{Product, memoize};
use super::tolerance_macro::has_raw_identifier;

/// Whether a macro input in `source` spells `fn name`. The scan for unseen
/// callers skips a declaration, but a macro may take the name out of one and
/// call it (`m!(fn price() {})` with `$name()` in the expansion), so the
/// tokens above do name the function there. A text the parser refuses, such as
/// one nested past the budget, may hold such an input.
pub(crate) fn macro_input_declares(source: &str, name: &str) -> bool {
    if !source.contains(name) {
        return false;
    }
    let Some(parse) = parse_clean_source_file(source) else {
        return true;
    };
    let tokens = code_tokens(parse.tree().syntax());
    tokens.windows(2).any(|pair| {
        pair[0].kind() == SyntaxKind::FN_KW
            && pair[1].text() == name
            && pair[1]
                .parent()
                .is_some_and(|parent| parent.kind() == SyntaxKind::TOKEN_TREE)
    })
}

/// The names of the closed macros `source` defines. `transparent` is the
/// caller's list of macros whose expansion calls no user function.
pub(crate) fn closed_local_macros(source: &str, transparent: &[&str]) -> BTreeSet<String> {
    // A cheap refusal: no `macro_rules` keyword, no local macro.
    if !source.contains("macro_rules") || source.contains("macro_use") || has_raw_identifier(source)
    {
        return BTreeSet::new();
    }
    memoize(Product::ClosedLocalMacros, 0, source, || {
        parse_clean_source_file(source)
            .map(|parse| closed_macros_in(parse.tree().syntax(), transparent, |_| false))
            .unwrap_or_default()
    })
}

/// The closed macros `source` defines or sees from its crate's other files,
/// whose definitions are `imported`.
///
/// A definition behind a `#[cfg(..)]` may be compiled out, and another
/// crate's macro of its name could then answer the call through a `use`. It
/// counts only when `declaring`, the text of the file and of every module
/// above it, brings in no macro from another crate that way.
pub(crate) fn closed_visible_macros(
    source: &str,
    imported: &ImportedMacros,
    declaring: Option<&[&str]>,
    transparent: &[&str],
) -> BTreeSet<String> {
    if imported.is_empty() || source.contains("macro_use") || has_raw_identifier(source) {
        return BTreeSet::new();
    }
    let Some(spliced) = splice_imported_macros(source, imported) else {
        return BTreeSet::new();
    };
    let Some(parse) = parse_clean_source_file(&spliced) else {
        return BTreeSet::new();
    };
    let elsewhere: Option<BTreeSet<String>> = declaring.and_then(|sources| {
        sources
            .iter()
            .map(|text| names_from_other_crates(text))
            .try_fold(BTreeSet::new(), |mut names, found| {
                names.extend(found?);
                Some(names)
            })
    });
    closed_macros_in(parse.tree().syntax(), transparent, |rule| {
        let cfg_free = rule
            .attrs()
            .all(|attr| !compact(attr.syntax()).starts_with("#[cfg("));
        let answered_elsewhere = || {
            elsewhere
                .as_ref()
                .is_none_or(|names| rule.name().is_none_or(|name| names.contains(name.text())))
        };
        rule.attrs().all(|attr| {
            let text = compact(attr.syntax());
            text == "#[macro_export]"
                || ["#[cfg(", "#[doc", "#[allow(", "#[warn(", "#[deny("]
                    .iter()
                    .any(|known| text.starts_with(known))
                || only_adds_docs(&text)
        }) && (cfg_free || !answered_elsewhere())
    })
}

/// Whether `attr` is a `#[cfg_attr(.., doc(..))]` that can add only docs.
/// More than one applied attribute is not read.
fn only_adds_docs(attr: &str) -> bool {
    let Some(inner) = attr
        .strip_prefix("#[cfg_attr(")
        .and_then(|rest| rest.strip_suffix(")]"))
    else {
        return false;
    };
    let mut depth = 0usize;
    let commas: Vec<usize> = inner
        .char_indices()
        .filter_map(|(at, ch)| {
            match ch {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                _ => {}
            }
            (ch == ',' && depth == 0).then_some(at)
        })
        .collect();
    matches!(commas.as_slice(), [at] if inner[at + 1..].starts_with("doc("))
}

fn compact(node: &SyntaxNode) -> String {
    node.text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect()
}

/// Every name a `use` in `source` takes from outside the crate and the
/// standard library. `None` when an unknown name could come in: a glob over
/// anything but the standard library, `super` or the crate root, or an
/// `extern crate` of another crate with `#[macro_use]`.
fn names_from_other_crates(source: &str) -> Option<BTreeSet<String>> {
    const STANDARD: [&str; 3] = ["std", "core", "alloc"];
    let parse = parse_clean_source_file(source)?;
    let root = parse.tree();
    let brings_macros = |item: &ast::ExternCrate| {
        item.attrs()
            .any(|attr| attr.syntax().text().to_string().contains("macro_use"))
            && !item
                .name_ref()
                .is_some_and(|name| STANDARD.contains(&name.text()))
    };
    if root
        .syntax()
        .descendants()
        .filter_map(ast::ExternCrate::cast)
        .any(|item| brings_macros(&item))
    {
        return None;
    }
    let mut names = BTreeSet::new();
    for item in root.syntax().descendants().filter_map(ast::Use::cast) {
        let text = compact(item.use_tree()?.syntax());
        let path = text.trim_start_matches("::");
        let head = path.split("::").next().unwrap_or_default();
        if STANDARD.contains(&head) {
            continue;
        }
        // `super::*`, `super::super::*` and `crate::*` bring in the modules
        // whose own `use` items are read here too.
        let above = path
            .strip_suffix("::*")
            .is_some_and(|path| path == "crate" || path.split("::").all(|part| part == "super"));
        if above {
            continue;
        }
        if text.contains('*') {
            return None;
        }
        names.extend(imported_names(item.syntax()));
    }
    Some(names)
}

/// `accepted` admits a definition that carries attributes.
fn closed_macros_in(
    root: &SyntaxNode,
    transparent: &[&str],
    accepted: impl Fn(&ast::MacroRules) -> bool,
) -> BTreeSet<String> {
    let includes = root
        .descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .any(|token| token.kind() == SyntaxKind::IDENT && token.text() == "include");
    let out_of_line_module = root
        .descendants()
        .filter_map(ast::Module::cast)
        .any(|module| module.item_list().is_none());
    let (counts, imported) = local_macro_names(root);
    if includes
        || out_of_line_module
        || transparent
            .iter()
            .any(|name| counts.contains_key(*name) || imported.contains(*name))
    {
        return BTreeSet::new();
    }
    // Each candidate with the local macros its definition invokes.
    let mut closed = BTreeMap::<String, BTreeSet<String>>::new();
    let mut definitions = BTreeMap::new();
    for rule in root.descendants().filter_map(ast::MacroRules::cast) {
        let Some(name) = rule.name().map(|name| name.text().to_string()) else {
            continue;
        };
        if counts.get(&name) != Some(&1)
            || imported.contains(&name)
            || (rule.attrs().next().is_some() && !accepted(&rule))
            || !is_item_position(rule.syntax())
            // The definition's own attributes were read above.
            || !rule
                .syntax()
                .parent()
                .is_some_and(|scope| supported_item_context(&scope))
        {
            continue;
        }
        if let Some(invoked) = rule
            .token_tree()
            .and_then(|tree| bare_invocations(tree.syntax()))
        {
            closed.insert(
                name.clone(),
                invoked
                    .into_iter()
                    .filter(|inner| !transparent.contains(&inner.as_str()))
                    .collect(),
            );
            definitions.insert(name, rule);
        }
    }
    // An invocation outside the definition's scope, or through a path, runs
    // some other macro of that name. Tokens are read, not call nodes, so one
    // nested in another macro's arguments counts too.
    let tokens = code_tokens(root);
    for (at, name) in tokens.iter().enumerate() {
        let Some(definition) = definitions.get(name.text()) else {
            continue;
        };
        if tokens.get(at + 1).map(|next| next.kind()) != Some(SyntaxKind::BANG)
            || definition
                .syntax()
                .text_range()
                .contains_range(name.text_range())
        {
            continue;
        }
        let in_scope = definition.syntax().text_range().end() <= name.text_range().start()
            && definition
                .syntax()
                .parent()
                .is_some_and(|scope| name.parent_ancestors().any(|ancestor| ancestor == scope));
        if !in_scope || qualified(&tokens, at) {
            closed.remove(name.text());
        }
    }
    // A macro is closed only while everything it invokes is.
    loop {
        let open: Vec<String> = closed
            .iter()
            .filter(|(_, invoked)| invoked.iter().any(|inner| !closed.contains_key(inner)))
            .map(|(name, _)| name.clone())
            .collect();
        if open.is_empty() {
            return closed.into_keys().collect();
        }
        for name in open {
            closed.remove(&name);
        }
    }
}

/// Keywords an expression, so also a negation, can follow directly.
const EXPRESSION_KEYWORDS: &[&str] = &["if", "while", "return", "match", "in", "break", "else"];

/// Whether the token at `at` is a path's later segment or a metavariable.
fn qualified(tokens: &[SyntaxToken], at: usize) -> bool {
    at.checked_sub(1)
        .and_then(|before| tokens.get(before))
        .is_some_and(|before| matches!(before.text(), "$" | ":" | "::"))
}

/// The macros a definition's tokens invoke by bare name, or `None` when one
/// is invoked through a path or a metavariable, or the tokens carry an
/// attribute.
fn bare_invocations(tree: &SyntaxNode) -> Option<BTreeSet<String>> {
    let tokens = code_tokens(tree);
    let mut invoked = BTreeSet::new();
    for (at, token) in tokens.iter().enumerate() {
        let next = tokens.get(at + 1).map(|next| next.kind());
        let opens = |kind: Option<SyntaxKind>| {
            matches!(
                kind,
                Some(SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_CURLY)
            )
        };
        match token.kind() {
            SyntaxKind::POUND if matches!(next, Some(SyntaxKind::L_BRACK | SyntaxKind::BANG)) => {
                return None;
            }
            SyntaxKind::BANG if opens(next) => {
                // `!(a && b)` after an operator, an opener or an expression
                // keyword is a negation.
                let Some(name) = at.checked_sub(1).and_then(|before| tokens.get(before)) else {
                    continue;
                };
                if name.kind() != SyntaxKind::IDENT {
                    let word = name.text().starts_with(|first: char| first.is_alphabetic());
                    if word && !EXPRESSION_KEYWORDS.contains(&name.text()) {
                        return None;
                    }
                    continue;
                }
                if qualified(&tokens, at - 1) {
                    return None;
                }
                invoked.insert(name.text().to_string());
            }
            _ => {}
        }
    }
    Some(invoked)
}

#[cfg(test)]
mod tests;
