//! #21212: added lines that declare an item but give it no behavior a
//! running test could observe.
//!
//! Three item shapes are set aside, each read from the clean parse of the
//! new source, never from the text of the added line:
//!
//! - a trait method declared without a body (`fn name(&self) -> u32;`): it
//!   only states what implementors provide, and each implementation's body
//!   carries its own findings;
//! - a trait declared with no items (`pub trait Marker {}`);
//! - a trait `impl` with no items whose trait is a standard marker (`Send`,
//!   `Sync`, `Unpin`, `Copy`, `Eq`, `UnwindSafe`, `RefUnwindSafe`), is a
//!   negative impl (`impl !Send for X {}`), or names a trait declared in the
//!   same file with no items.
//!
//! A default trait method, an `impl` with any item (`Drop`, `Deref` and its
//! `Target`), an empty `impl` of any other trait (its default methods become
//! callable), an associated constant or type, and a line that holds anything
//! besides the item all keep their probe. A line is set aside only when every
//! byte of it outside the item is whitespace. A source that does not parse
//! cleanly sets nothing aside.

use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::ast::HasName;
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, ast};
use std::collections::BTreeSet;

/// Standard traits with no items and no effect on what a call does.
const MARKER_TRAITS: &[&str] = &[
    "Send",
    "Sync",
    "Unpin",
    "Copy",
    "Eq",
    "UnwindSafe",
    "RefUnwindSafe",
];

/// Lines of one file's declaration-only items.
#[derive(Debug, Default)]
pub(super) struct DeclarationOnlyLines {
    lines: BTreeSet<usize>,
}

impl DeclarationOnlyLines {
    /// Reads `source`. `None`, or a source that does not parse cleanly,
    /// sets nothing aside.
    pub(super) fn of(source: Option<&str>) -> Self {
        let Some(source) = source else {
            return Self::default();
        };
        let Some(parse) = parse_clean_source_file(source) else {
            return Self::default();
        };
        let root = parse.tree();
        let line_starts = std::iter::once(0)
            .chain(source.match_indices('\n').map(|(at, _)| at + 1))
            .collect::<Vec<_>>();
        let traits = root
            .syntax()
            .descendants()
            .filter_map(ast::Trait::cast)
            .filter_map(|item| Some((item.name()?.text().to_string(), has_no_items(&item))))
            .collect::<Vec<_>>();
        let empty_local_trait = |name: &str| {
            let mut same = traits.iter().filter(|(trait_name, _)| trait_name == name);
            same.clone().next().is_some() && same.all(|(_, empty)| *empty)
        };
        let mut out = Self::default();
        for node in root.syntax().descendants() {
            let declaration_only = if let Some(function) = ast::Fn::cast(node.clone()) {
                function.body().is_none()
                    && node
                        .parent()
                        .filter(|list| list.kind() == SyntaxKind::ASSOC_ITEM_LIST)
                        .and_then(|list| list.parent())
                        .is_some_and(|owner| owner.kind() == SyntaxKind::TRAIT)
            } else if let Some(item) = ast::Trait::cast(node.clone()) {
                has_no_items(&item)
            } else if let Some(item) = ast::Impl::cast(node.clone()) {
                impl_is_marker(&item, &empty_local_trait)
            } else {
                false
            };
            if declaration_only {
                out.lines.extend(item_lines(&node, source, &line_starts));
            }
        }
        out
    }

    /// Whether `line` lies wholly in a declaration-only item.
    pub(super) fn contains(&self, line: usize) -> bool {
        self.lines.contains(&line)
    }
}

fn has_no_items(item: &ast::Trait) -> bool {
    item.assoc_item_list()
        .is_some_and(|list| list.assoc_items().next().is_none())
}

fn impl_is_marker(item: &ast::Impl, empty_local_trait: &dyn Fn(&str) -> bool) -> bool {
    let Some(ast::Type::PathType(trait_type)) = item.trait_() else {
        return false;
    };
    if !item
        .assoc_item_list()
        .is_some_and(|list| list.assoc_items().next().is_none())
    {
        return false;
    }
    if item.excl_token().is_some() {
        return true;
    }
    let Some(segment) = trait_type.path().and_then(|path| path.segment()) else {
        return false;
    };
    if segment
        .syntax()
        .children()
        .any(|child| child.kind() == SyntaxKind::GENERIC_ARG_LIST)
    {
        return false;
    }
    let Some(name) = segment.name_ref() else {
        return false;
    };
    let name = name.text().to_string();
    if empty_local_trait(&name) {
        return true;
    }
    // A same-named trait in this file with items is not the standard marker.
    MARKER_TRAITS.contains(&name.as_str()) && !local_trait_named(item, &name)
}

fn local_trait_named(item: &ast::Impl, name: &str) -> bool {
    item.syntax()
        .ancestors()
        .last()
        .into_iter()
        .flat_map(|root| root.descendants())
        .filter_map(ast::Trait::cast)
        .any(|other| other.name().is_some_and(|other| other.text() == name))
}

/// 1-based lines made only of `node`'s text (outer attributes and comments
/// excluded) and whitespace.
fn item_lines(node: &SyntaxNode, source: &str, line_starts: &[usize]) -> Vec<usize> {
    let Some(start) = node
        .children_with_tokens()
        .find(|element| {
            !matches!(
                element.kind(),
                SyntaxKind::ATTR | SyntaxKind::COMMENT | SyntaxKind::WHITESPACE
            )
        })
        .map(|element| usize::from(element.text_range().start()))
    else {
        return Vec::new();
    };
    let end = usize::from(node.text_range().end());
    let Some(last_byte) = end.checked_sub(1) else {
        return Vec::new();
    };
    let line_of = |offset: usize| line_starts.partition_point(|at| *at <= offset);
    (line_of(start)..=line_of(last_byte))
        .filter(|line| {
            let Some(from) = line_starts.get(line - 1).copied() else {
                return false;
            };
            let to = line_starts.get(*line).copied().unwrap_or(source.len());
            let before = source.get(from..start.clamp(from, to)).unwrap_or("x");
            let after = source.get(end.clamp(from, to)..to).unwrap_or("x");
            before.trim().is_empty() && after.trim().is_empty()
        })
        .collect()
}

#[cfg(test)]
mod tests;
