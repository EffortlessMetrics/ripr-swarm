//! Bounded expansion of a same-file `macro_rules!` that defines one function
//! (RIPR-SPEC-0240 generated owner, #9478).
//!
//! A source file can define the function a test calls through an
//! item-position macro invocation:
//!
//! ```text
//! macro_rules! def_add {
//!     ($name:ident, $n:expr) => {
//!         pub fn $name(x: u32) -> u32 {
//!             x + $n
//!         }
//!     };
//! }
//! def_add!(add_five, 2 + 3);
//! ```
//!
//! The parser sees an opaque token tree at the invocation, so no function
//! fact covers it. This module is not a macro evaluator. It expands exactly
//! one shape and refuses everything else:
//!
//! - the invocation is at item position, on one line, has no attribute and
//!   names the macro by a plain identifier; an invocation inside another
//!   macro's tokens is never an item, so it is never read;
//! - the definition is the only `macro_rules!` (or `macro`) of that name in
//!   the file, no `use` in the file imports the name, it sits directly in the
//!   file or an inline module, before the invocation and in a scope that
//!   encloses it, and neither it nor any enclosing item carries an attribute
//!   that could drop or rewrite it (`#[macro_export]` included: an exported
//!   macro can be invoked from elsewhere with other arguments);
//! - the definition has exactly one arm, whose matcher is comma-separated
//!   `$name:fragment` metavariables and whose transcriber has no repetition
//!   `$( .. )`, no `$crate`, no comment and no macro call;
//! - every argument fits its fragment as ripr reads it, with no trailing
//!   comma and no macro call or comment in the arguments;
//! - the substituted text parses cleanly as exactly one `fn` item with no
//!   attribute, a body and a declared return type.
//!
//! The expansion is rendered on one line (whitespace runs collapse to one
//! space; a string literal holding a line break refuses), so the facts it
//! yields can all be pinned to the invocation line.

use ra_ap_syntax::ast::{HasAttrs, HasModuleItem, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxToken, ast};

use super::local_test_macros::{
    argument_fits, in_definition_scope, inner_elements, invocation_ends_with_comma,
    is_item_position, local_macro_names, simple_matcher, substitute, top_level_arguments,
};
use super::nesting::parse_clean_source_file;
use super::owner_pin::supported_item_context;
use super::ra::LineIndex;

/// The one function an item-position macro invocation defines, as one line
/// of Rust source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExpandedOwnerMacro {
    /// The macro the invocation names (`def_add`).
    pub macro_name: String,
    /// The function the expansion defines (`add_five`).
    pub owner_name: String,
    /// The 1-based line the invocation sits on.
    pub line: usize,
    /// The expanded `fn` item, on one line.
    pub text: String,
}

/// Expands the item-position invocation on `line` of `source` when it fits
/// the bounded shape in the module docs; `None` otherwise.
pub(crate) fn expand_owner_macro_at(source: &str, line: usize) -> Option<ExpandedOwnerMacro> {
    if !source.contains("macro_rules") || !source.contains('!') {
        return None;
    }
    let parse = parse_clean_source_file(source)?;
    let root = parse.tree();
    let lines = LineIndex::new(source);
    let mut calls = root
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| is_item_position(call.syntax()))
        .filter(|call| {
            let range = call.syntax().text_range();
            lines.line(range.start()) <= line && line <= lines.line_for_range_end(range.end())
        });
    let call = calls.next()?;
    if calls.next().is_some() {
        return None;
    }
    let range = call.syntax().text_range();
    if lines.line(range.start()) != line || lines.line_for_range_end(range.end()) != line {
        return None;
    }
    let path = call.path()?;
    if path.qualifier().is_some()
        || path.segment()?.syntax().text().to_string() != path.syntax().text().to_string()
    {
        return None;
    }
    let name = path.syntax().text().to_string();
    if name.starts_with("r#") || call.attrs().next().is_some() {
        return None;
    }
    if !supported_item_context(call.syntax()) {
        return None;
    }
    let (counts, imported) = local_macro_names(root.syntax());
    // Textual `macro_rules!` scope wins over a glob import for an
    // unqualified invocation; a named import of the same name is ambiguous.
    if counts.get(&name) != Some(&1) || imported.contains(&name) {
        return None;
    }
    let definition = root
        .syntax()
        .descendants()
        .filter_map(ast::MacroRules::cast)
        .find(|rule| {
            rule.name()
                .is_some_and(|rule_name| rule_name.text() == name)
        })?;
    if definition.attrs().next().is_some()
        || !is_item_position(definition.syntax())
        || !supported_item_context(definition.syntax())
        || !in_definition_scope(&call, &definition)
    {
        return None;
    }
    let invocation = call.token_tree()?;
    if invocation_ends_with_comma(&invocation)
        || has_comment_or_macro_call(&code_and_comments(invocation.syntax()))
    {
        return None;
    }
    let (matcher, transcriber) = single_arm(&definition)?;
    let variables = simple_matcher(&matcher)?;
    let transcriber_tokens = code_and_comments(&transcriber);
    if has_comment_or_macro_call(&transcriber_tokens)
        || has_repetition_or_crate(&transcriber_tokens)
    {
        return None;
    }
    let arguments = top_level_arguments(&invocation)?;
    if arguments.len() != variables.len() {
        return None;
    }
    for ((_, fragment), argument) in variables.iter().zip(&arguments) {
        if argument_fits(fragment, argument) != Some(true) {
            return None;
        }
    }
    let text = substitute(&transcriber, |variable| {
        let position = variables.iter().position(|(name, _)| name == variable)?;
        Some((variables[position].1.as_str(), arguments.get(position)?))
    })?;
    let (owner_name, text) = one_function_on_one_line(&text)?;
    Some(ExpandedOwnerMacro {
        macro_name: name,
        owner_name,
        line,
        text,
    })
}

/// The start offset of the item-position invocation on `line` of `source`
/// when it is the owner-macro invocation that generates `name` (the bounded
/// shape of [`expand_owner_macro_at`]). That invocation is the generated
/// owner's definition site, so a scope reader must not count it as another
/// item binding `name`.
pub(crate) fn generated_owner_invocation_start(
    source: &str,
    line: usize,
    name: &str,
) -> Option<u32> {
    let expansion = expand_owner_macro_at(source, line)?;
    if expansion.owner_name != name {
        return None;
    }
    let parse = parse_clean_source_file(source)?;
    let lines = LineIndex::new(source);
    let root = parse.tree();
    let call = root
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .find(|call| {
            is_item_position(call.syntax())
                && lines.line(call.syntax().text_range().start()) == line
        })?;
    Some(call.syntax().text_range().start().into())
}

/// Byte range of the bounded owner-macro definition's transcriber in
/// `source`. An unindexed `fn` spelling inside it is the template, not a
/// rival definition of the generated owner (#19550).
pub(crate) fn generated_owner_macro_template_span(
    source: &str,
    line: usize,
    name: &str,
) -> Option<std::ops::Range<usize>> {
    let expansion = expand_owner_macro_at(source, line)?;
    if expansion.owner_name != name {
        return None;
    }
    let parse = parse_clean_source_file(source)?;
    let root = parse.tree();
    let definition = root
        .syntax()
        .descendants()
        .filter_map(ast::MacroRules::cast)
        .find(|rule| {
            rule.name()
                .is_some_and(|rule_name| rule_name.text() == expansion.macro_name)
        })?;
    let (_, transcriber) = single_arm(&definition)?;
    let range = transcriber.text_range();
    Some(range.start().into()..range.end().into())
}

/// [`expand_owner_macro_at`] for the same file with the invocation on
/// `line` replaced by `invocation` (the old side of a one-line edit). The
/// rest of the source, the definition included, is read as it is now, so a
/// caller must only use this when the diff leaves every other line alone.
pub(crate) fn expand_owner_macro_with_invocation(
    source: &str,
    line: usize,
    invocation: &str,
) -> Option<ExpandedOwnerMacro> {
    let invocation = invocation.trim();
    if invocation.contains('\n') || invocation.is_empty() {
        return None;
    }
    let mut rebuilt = String::with_capacity(source.len() + invocation.len());
    let mut found = false;
    for (index, physical) in source.split_inclusive('\n').enumerate() {
        if index + 1 == line {
            let indent_len = physical.len() - physical.trim_start().len();
            let ending = if physical.ends_with("\r\n") {
                "\r\n"
            } else if physical.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            rebuilt.push_str(&physical[..indent_len]);
            rebuilt.push_str(invocation);
            rebuilt.push_str(ending);
            found = true;
        } else {
            rebuilt.push_str(physical);
        }
    }
    if !found {
        return None;
    }
    expand_owner_macro_at(&rebuilt, line)
}

/// The tail expressions of two one-line expansions of the same owner that
/// differ only there: `(before_tail, tail)`. Any other difference (a
/// parameter, the return type, a statement) refuses, since then the edit is
/// not confined to the value the function returns.
pub(crate) fn changed_owner_tail(before: &str, after: &str) -> Option<(String, String)> {
    let (before_prefix, before_tail, before_suffix) = split_at_tail(before)?;
    let (after_prefix, after_tail, after_suffix) = split_at_tail(after)?;
    (before_prefix == after_prefix && before_suffix == after_suffix && before_tail != after_tail)
        .then_some((before_tail, after_tail))
}

fn split_at_tail(text: &str) -> Option<(String, String, String)> {
    let parse = parse_clean_source_file(text)?;
    let root = parse.tree();
    let ast::Item::Fn(function) = root.items().next()? else {
        return None;
    };
    let tail = function.body()?.stmt_list()?.tail_expr()?;
    let range = tail.syntax().text_range();
    let (start, end) = (usize::from(range.start()), usize::from(range.end()));
    Some((
        text.get(..start)?.to_string(),
        text.get(start..end)?.to_string(),
        text.get(end..)?.to_string(),
    ))
}

/// The matcher and transcriber of a one-arm definition.
fn single_arm(
    definition: &ast::MacroRules,
) -> Option<(ra_ap_syntax::SyntaxNode, ra_ap_syntax::SyntaxNode)> {
    let body = definition.token_tree()?;
    let elements = inner_elements(body.syntax());
    let (matcher, eq, gt, transcriber) = (
        elements.first()?.as_node()?.clone(),
        elements.get(1)?,
        elements.get(2)?,
        elements.get(3)?.as_node()?.clone(),
    );
    if eq.kind() != SyntaxKind::EQ || gt.kind() != SyntaxKind::R_ANGLE {
        return None;
    }
    match elements.get(4..)? {
        [] => {}
        [separator] if separator.kind() == SyntaxKind::SEMICOLON => {}
        _ => return None,
    }
    Some((matcher, transcriber))
}

fn code_and_comments(node: &ra_ap_syntax::SyntaxNode) -> Vec<SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() != SyntaxKind::WHITESPACE)
        .collect()
}

/// A comment (which the one-line rendering could turn into code) or a
/// macro call `name!(..)` / `$name!(..)`, which runs text ripr does not read.
fn has_comment_or_macro_call(tokens: &[SyntaxToken]) -> bool {
    tokens
        .iter()
        .any(|token| token.kind() == SyntaxKind::COMMENT)
        || tokens.windows(3).any(|window| {
            window[1].kind() == SyntaxKind::BANG
                && (window[0].kind() == SyntaxKind::IDENT
                    || window[0].kind().is_keyword(ra_ap_syntax::Edition::CURRENT))
                && matches!(
                    window[2].kind(),
                    SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_CURLY
                )
        })
}

/// A repetition `$( .. )` or `$crate` in a transcriber.
fn has_repetition_or_crate(tokens: &[SyntaxToken]) -> bool {
    tokens.windows(2).any(|window| {
        window[0].kind() == SyntaxKind::DOLLAR
            && (window[1].kind() == SyntaxKind::L_PAREN || window[1].text() == "crate")
    })
}

/// The name of the one `fn` item `text` holds, and the item on one line.
fn one_function_on_one_line(text: &str) -> Option<(String, String)> {
    let parse = parse_clean_source_file(text)?;
    let root = parse.tree();
    let mut items = root.items();
    let ast::Item::Fn(function) = items.next()? else {
        return None;
    };
    if items.next().is_some()
        || function.attrs().next().is_some()
        || function.body().is_none()
        || function.ret_type().is_none()
    {
        return None;
    }
    let name = function.name()?.text().to_string();
    if name.starts_with("r#") {
        return None;
    }
    let mut line = String::with_capacity(text.len());
    for token in code_and_comments(function.syntax()) {
        if token.kind() == SyntaxKind::COMMENT || token.text().contains(['\n', '\r']) {
            return None;
        }
        if !line.is_empty() && follows_whitespace(&token) {
            line.push(' ');
        }
        line.push_str(token.text());
    }
    Some((name, line))
}

/// Whether whitespace preceded `token` in the expansion: the one-line
/// rendering keeps one space there and none elsewhere, so it reads as the
/// usual spelling (`x + (2 + 3)`).
fn follows_whitespace(token: &SyntaxToken) -> bool {
    token
        .prev_token()
        .is_some_and(|previous| previous.kind() == SyntaxKind::WHITESPACE)
}

#[cfg(test)]
mod tests;
