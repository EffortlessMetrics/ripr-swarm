//! #23036: the test crates whose name means the crate in every module.
//!
//! `#[tokio::test]` runs the body only while `tokio` is the crate. One
//! file cannot show that once its module holds a glob import, a derive or
//! another crate's macro: each might bring in some other `tokio`. The
//! workspace can: a module that shadows the crate has to write the name,
//! as a `mod`, an item, a rename or an import. When no source of the
//! workspace does, no glob, attribute or macro of it can bring one in.
//!
//! Another crate cannot bring one in either. A prelude that re-exports
//! `tokio` hands out the crate itself. Where the package depends on `tokio`, an
//! unrelated one that a macro of another crate emits, or that a glob brings,
//! does not compile beside `#[tokio::test]`: rustc reports the name as
//! ambiguous (E0659). What stays outside this reading, like a manifest rename:
//! generated code that is not in the repository, an outside crate that exports
//! its own `tokio` to a package without the real one, and a macro that takes the
//! first part of a path in its arguments and gives that name to something else.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ra_ap_syntax::ast;
use ra_ap_syntax::{AstNode, NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken};

use super::unseen_glob_twin::{fragment_source, sole_string_literal};
use super::{OwnerPinSyntax, RustIndex, strip_raw};
use crate::analysis::facts::repository_relative_target;
use crate::analysis::syntax::{
    TRUSTED_ATTRIBUTE_CRATES, parse_clean_source_file, use_rebinds_crate_name,
};

/// The test crates `source` names whose name no source of the workspace
/// gives to anything else, in the order of [`TRUSTED_ATTRIBUTE_CRATES`].
pub(super) fn settled_crates(
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
    source: &str,
) -> Vec<&'static str> {
    TRUSTED_ATTRIBUTE_CRATES
        .iter()
        .copied()
        .filter(|krate| source.contains(*krate))
        .filter(|krate| {
            *syntax
                .settled_crates
                .get_or_build(krate, || !workspace_rebinds(index, syntax, krate))
        })
        .collect()
}

fn workspace_rebinds(index: &RustIndex, syntax: &OwnerPinSyntax, krate: &str) -> bool {
    index.files().iter().any(|(file, facts)| {
        facts.source.contains(krate)
            && index
                .source_syntax
                .get(index, file)
                .and_then(|syntax| syntax.tree())
                .is_none_or(|tree| source_rebinds(tree.syntax(), krate))
    }) || syntax
        .pasted_sources
        .get_or_init(|| pasted_sources(index))
        .iter()
        .any(|source| {
            source.as_ref().is_none_or(|source| {
                source.contains(krate)
                    && parse_clean_source_file(source)
                        .is_none_or(|parse| source_rebinds(parse.tree().syntax(), krate))
            })
        })
}

/// The text of every file an `include!` of a literal path pastes and the
/// index does not hold, and of those they paste. `None` stands for a file that
/// is there and was not read, for its size or its encoding.
fn pasted_sources(index: &RustIndex) -> Vec<Option<String>> {
    let mut seen = BTreeSet::new();
    let mut sources = Vec::new();
    for (file, facts) in index.files().iter() {
        if facts.source.contains("include")
            && let Some(tree) = index
                .source_syntax
                .get(index, file)
                .and_then(|syntax| syntax.tree())
        {
            add_pasted_sources(index, file, tree.syntax(), &mut seen, &mut sources);
        }
    }
    sources
}

fn add_pasted_sources(
    index: &RustIndex,
    origin: &Path,
    node: &SyntaxNode,
    seen: &mut BTreeSet<PathBuf>,
    sources: &mut Vec<Option<String>>,
) {
    for call in node.descendants().filter_map(ast::MacroCall::cast) {
        let include = call
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| strip_raw(name.text()) == "include");
        let Some(target) = call
            .token_tree()
            .filter(|_| include)
            .and_then(|arguments| sole_string_literal(&arguments))
            .and_then(|literal| repository_relative_target(origin, Path::new(&literal)))
        else {
            continue;
        };
        if index.files().get(&target).is_some() || !seen.insert(target.clone()) {
            continue;
        }
        let Some(source) = fragment_source(index, &target) else {
            if is_in_the_checkout(index, &target) {
                sources.push(None);
            }
            continue;
        };
        if source.contains("include")
            && let Some(parse) = parse_clean_source_file(&source)
        {
            add_pasted_sources(index, &target, parse.tree().syntax(), seen, sources);
        }
        sources.push(Some(source));
    }
}

/// Whether `target` is there at all; one that is not is build output.
fn is_in_the_checkout(index: &RustIndex, target: &Path) -> bool {
    index
        .workspace_authority
        .as_ref()
        .is_none_or(|authority| authority.root.join(target).symlink_metadata().is_ok())
}

/// Whether anything under `file` gives the name `krate` to something else.
fn source_rebinds(file: &SyntaxNode, krate: &str) -> bool {
    use_rebinds_crate_name(file, krate)
        || file
            .descendants_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .any(|token| {
                token.kind() == SyntaxKind::IDENT
                    && strip_raw(token.text()) == krate
                    && token_rebinds(&token)
            })
}

/// Whether `token`, spelled like the crate, may declare an item. A name
/// among macro tokens only heads a path when `::` follows; anything else
/// there may end up as the name of an item.
fn token_rebinds(token: &SyntaxToken) -> bool {
    let Some(parent) = token.parent() else {
        return true;
    };
    if parent.kind() == SyntaxKind::TOKEN_TREE {
        return !heads_a_path(token);
    }
    // A reference names what is already there; `use` was read apart.
    ast::Name::can_cast(parent.kind())
        && parent.parent().is_none_or(|owner| {
            !matches!(
                owner.kind(),
                SyntaxKind::IDENT_PAT | SyntaxKind::RECORD_FIELD | SyntaxKind::VARIANT
            )
        })
}

/// Whether `::` and a further name follow, so the token is not the last
/// part of a path (`x::tokio::{self}` binds the name).
fn heads_a_path(token: &SyntaxToken) -> bool {
    let mut following = std::iter::successors(next_significant(token), next_significant);
    let mut colons = 0;
    let after = loop {
        match following.next() {
            Some(next) if next.kind() == SyntaxKind::COLON2 => colons += 2,
            Some(next) if next.kind() == SyntaxKind::COLON => colons += 1,
            other => break other,
        }
    };
    colons == 2
        && after.is_some_and(|next| {
            next.kind() == SyntaxKind::IDENT
                || next.kind() == SyntaxKind::L_CURLY
                    && next.parent().is_some_and(|tree| {
                        !tree
                            .descendants_with_tokens()
                            .any(|token| token.kind() == SyntaxKind::SELF_KW)
                    })
        })
}

fn next_significant(token: &SyntaxToken) -> Option<SyntaxToken> {
    std::iter::successors(token.next_token(), SyntaxToken::next_token)
        .find(|next| !next.kind().is_trivia())
}

#[cfg(test)]
#[path = "settled_crates/tests.rs"]
mod tests;
