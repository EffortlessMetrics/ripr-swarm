//! Whether a test outside the ones read may run an owner whose change the read
//! tests all agree with.
//!
//! The related tests are the ones that name the owner. A test of another
//! function that calls it (`total(3)`, where `total` returns `padded(n) + 1`)
//! runs both versions too and may fail on one of them, wherever the two stand.
//! Such a test is not read, so the change keeps its credit.

use super::super::facts::{FunctionSummary, RustIndex};
use super::super::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxToken, ast,
    ast::{HasAttrs, HasName},
};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// How many files are read before the callers count as unknown.
const MAX_FILES: usize = 64;

/// Whether a test that `read` does not hold may run `owner`: one in another
/// file that names it or a function that runs it, or one of `read` that runs it
/// through another file. Functions are told apart by name alone, and a name
/// that is not called may be a value that runs the owner, so both say "may".
pub(in crate::analysis) fn runs_from_another_file(
    owner: &FunctionSummary,
    read: &BTreeSet<&PathBuf>,
    index: &RustIndex,
) -> bool {
    let mut unread: Vec<(bool, &str)> = index
        .files()
        .iter()
        .map(|(path, file)| (read.contains(path), file.data().source.as_ref()))
        .collect();
    let mut mentions: Vec<Mention> = Vec::new();
    let mut parsed = 0;
    let mut runs = BTreeSet::from([owner.name.clone()]);
    loop {
        let (named, rest): (Vec<_>, Vec<_>) = unread
            .into_iter()
            .partition(|(_, source)| runs.iter().any(|name| source.contains(name.as_str())));
        unread = rest;
        parsed += named.len();
        if parsed > MAX_FILES {
            return true;
        }
        for (is_read, source) in &named {
            let Some(found) = mentions_of(source, *is_read) else {
                return true;
            };
            mentions.extend(found);
        }
        let known = runs.len();
        runs = closure(runs, mentions.iter());
        if named.is_empty() && runs.len() == known {
            break;
        }
    }
    let near = closure(
        BTreeSet::from([owner.name.clone()]),
        mentions.iter().filter(|mention| mention.is_read),
    );
    mentions
        .iter()
        .filter(|mention| runs.contains(&mention.name))
        .any(|mention| match mention.from {
            // The caller asks about these files' own functions.
            _ if mention.is_read && near.contains(&mention.name) => false,
            From::Function(_) => false,
            From::Test | From::Unknown => true,
        })
}

/// `names` with every function that spells one of them, directly or through
/// one another.
fn closure<'a>(
    mut names: BTreeSet<String>,
    mentions: impl Iterator<Item = &'a Mention> + Clone,
) -> BTreeSet<String> {
    loop {
        let more: Vec<String> = mentions
            .clone()
            .filter(|mention| names.contains(&mention.name))
            .filter_map(|mention| match &mention.from {
                From::Function(from) if !names.contains(from) => Some(from.clone()),
                _ => None,
            })
            .collect();
        if more.is_empty() {
            return names;
        }
        names.extend(more);
    }
}

/// One name a file spells.
struct Mention {
    name: String,
    from: From,
    /// Whether it stands in the owner's file or a file of the read tests.
    is_read: bool,
}

/// What spells a name.
enum From {
    Test,
    Function(String),
    /// A constant, a renaming import, a macro, a trait's method, which an
    /// operator or a macro may call, or a value that is not called.
    Unknown,
}

/// The names `source` spells that may be a function. `None` when it does not
/// parse.
fn mentions_of(source: &str, is_read: bool) -> Option<Vec<Mention>> {
    let parse = parse_clean_source_file_memoized(source)?;
    let mentions = parse
        .tree()
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT)
        .filter_map(|token| {
            Some(Mention {
                from: spelled_by(&token)?,
                name: token.text().to_string(),
                is_read,
            })
        });
    Some(mentions.collect())
}

/// What spells `token`, or `None` when it cannot be a function: a declaration,
/// a plain import, a field or a local of the function around it.
fn spelled_by(token: &SyntaxToken) -> Option<From> {
    if token
        .parent()
        .is_some_and(|parent| ast::Name::can_cast(parent.kind()))
    {
        return None;
    }
    let mut next = beside(token, SyntaxToken::next_token);
    let (first, second) = (next.next(), next.next());
    let called = first == Some(SyntaxKind::L_PAREN);
    // `total::<u8>(3)`; a macro's `::` may be two tokens.
    let is_path = first == Some(SyntaxKind::COLON2)
        || (first == Some(SyntaxKind::COLON) && second == Some(SyntaxKind::COLON));
    let is_field = first == Some(SyntaxKind::COLON)
        || beside(token, SyntaxToken::prev_token).next() == Some(SyntaxKind::DOT);
    if is_field && !called && !is_path {
        return None;
    }
    if is_local(token) {
        return None;
    }
    for node in token.parent_ancestors() {
        if let Some(import) = ast::UseTree::cast(node.clone()) {
            return import.rename().map(|_| From::Unknown);
        }
        let Some(function) = ast::Fn::cast(node) else {
            continue;
        };
        if function
            .attrs()
            .any(|attribute| attribute.syntax().text().to_string().contains("test"))
        {
            return Some(From::Test);
        }
        let of_trait = function
            .syntax()
            .ancestors()
            .find_map(ast::Impl::cast)
            .is_some_and(|block| block.trait_().is_some());
        if of_trait || !called {
            return Some(From::Unknown);
        }
        return Some(function.name().map_or(From::Unknown, |name| {
            From::Function(name.text().to_string())
        }));
    }
    Some(From::Unknown)
}

/// The kinds of the tokens beside `token` that are not spaces or comments.
fn beside(
    token: &SyntaxToken,
    step: impl Fn(&SyntaxToken) -> Option<SyntaxToken>,
) -> impl Iterator<Item = SyntaxKind> {
    std::iter::successors(step(token), step)
        .map(|beside| beside.kind())
        .filter(|kind| !kind.is_trivia())
}

/// Whether `token` reads a parameter or an earlier `let` of the functions
/// around it. A pattern that is not one plain name is not looked at.
fn is_local(token: &SyntaxToken) -> bool {
    let binds = |pattern: Option<ast::Pat>| {
        matches!(pattern, Some(ast::Pat::IdentPat(pattern))
            if pattern.name().is_some_and(|name| name.text() == token.text()))
    };
    // An item inside a function does not see the function's locals.
    for node in token.parent_ancestors() {
        if let Some(block) = ast::StmtList::cast(node.clone()) {
            let earlier = block
                .syntax()
                .children()
                .filter_map(ast::LetStmt::cast)
                .filter(|binding| binding.syntax().text_range().end() <= token.text_range().start())
                .any(|binding| binds(binding.pat()));
            if earlier {
                return true;
            }
        }
        if let Some(function) = ast::Fn::cast(node) {
            return function
                .param_list()
                .is_some_and(|list| list.params().any(|parameter| binds(parameter.pat())));
        }
    }
    false
}
