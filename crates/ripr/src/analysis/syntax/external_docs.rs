//! Whether a Rust source pulls documentation in from outside its own text
//! (`#![doc = include_str!(..)]`, `#[doc = concat!(..)]`), so doctests ripr
//! does not index may call any workspace function (#13754).
//!
//! The file-fact producer answers this from the parse it already holds and
//! stores the answer with the file's facts, so the unseen-reach scan reads one
//! bit per file instead of re-parsing the workspace on every run.

use ra_ap_syntax::{AstNode, AstToken, SyntaxKind, SyntaxNode, ast};
use std::path::PathBuf;

/// Whitespace the gate skips between `doc` and `=`: Unicode `White_Space`
/// plus the two marks Rust's lexer also treats as whitespace
/// (`Pattern_White_Space`) that `char::is_whitespace` leaves out.
fn rust_or_unicode_whitespace(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{200E}' | '\u{200F}')
}

/// The cheap text gate in front of the parse: a source that never spells
/// `doc` and `!` cannot include external docs. A source known to parse
/// cleanly (`clean`: the file-fact producer already parsed it without
/// errors) also needs a `doc` followed by `=`, because a key-value `doc`
/// attribute has the `=` token right after its name with only whitespace or
/// a comment between. A following `/` (a possible comment) keeps the source
/// a candidate. An unclean source stays a candidate on the first test alone:
/// the scan answers `true` for a source it cannot parse.
pub(crate) fn may_include_external_docs(source: &str, clean: bool) -> bool {
    source.contains("doc")
        && source.contains('!')
        && (!clean
            || source.match_indices("doc").any(|(at, name)| {
                source[at + name.len()..]
                    .trim_start_matches(rust_or_unicode_whitespace)
                    .starts_with(['=', '/'])
            }))
}

/// Whether any attribute under `root`, read through `cfg_attr`, is a
/// key-value `doc` whose value is not a literal.
pub(crate) fn tree_includes_external_docs(root: &SyntaxNode) -> bool {
    external_doc_values(root).next().is_some()
}

/// The value of every key-value `doc` attribute under `root`, read through
/// `cfg_attr`, that is not a literal. `None` is a value that did not parse.
fn external_doc_values(root: &SyntaxNode) -> impl Iterator<Item = Option<ast::Expr>> {
    root.descendants()
        .filter_map(ast::Attr::cast)
        .filter_map(|attribute| attribute.meta())
        .flat_map(|meta| meta.skip_cfg_attrs())
        .filter(|meta| meta.simple_name().is_some_and(|name| name == "doc"))
        .filter_map(|meta| match meta {
            ast::Meta::KeyValueMeta(value) => Some(value.expr()),
            _ => None,
        })
        .filter(|value| !matches!(value, Some(ast::Expr::Literal(_))))
}

/// The path of each external doc value in `source` when every one of them is
/// exactly `include_str!("literal")` (#21271), as in the usual
/// `#[doc = include_str!("../README.md")]` that runs a README as doctests.
///
/// `None` when another value (`concat!(..)`, `env!(..)`, a macro) may hold text
/// ripr cannot find, or when the file spells `include_str` anywhere but in a
/// macro call, since it may then declare or import its own.
pub(crate) fn literal_doc_includes(source: &str) -> Option<Vec<PathBuf>> {
    let builtin = source.match_indices("include_str").all(|(at, name)| {
        source[at + name.len()..]
            .trim_start_matches(rust_or_unicode_whitespace)
            .starts_with('!')
    });
    if !builtin {
        return None;
    }
    let parse = super::parse_clean_source_file(source)?;
    external_doc_values(parse.tree().syntax())
        .map(|value| literal_include_str(&value?))
        .collect()
}

/// The literal path of `include_str!("..")`, with an optional trailing comma.
fn literal_include_str(value: &ast::Expr) -> Option<PathBuf> {
    let ast::Expr::MacroExpr(value) = value else {
        return None;
    };
    let call = value.macro_call()?;
    if call.path()?.syntax().text() != "include_str" {
        return None;
    }
    let arguments = call.token_tree()?;
    let mut tokens = arguments
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia());
    let (Some(_open), Some(path)) = (tokens.next(), tokens.next()) else {
        return None;
    };
    let rest: Vec<SyntaxKind> = tokens.map(|token| token.kind()).collect();
    if !matches!(rest.as_slice(), [_] | [SyntaxKind::COMMA, _]) {
        return None;
    }
    let path = ast::String::cast(path)?;
    Some(PathBuf::from(path.value().ok()?.as_ref()))
}

/// The answer for `source` given its clean parse `tree`: exactly what the
/// unseen-reach scan computes for a clean source (the text gate, then the
/// attribute scan of that same parse).
pub(crate) fn parsed_source_includes_external_docs(source: &str, tree: &ast::SourceFile) -> bool {
    may_include_external_docs(source, true) && tree_includes_external_docs(tree.syntax())
}
