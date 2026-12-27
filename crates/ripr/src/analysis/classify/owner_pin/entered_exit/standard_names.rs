//! Whether the names an owner's body spells keep their standard meaning where
//! the owner is declared: `String`, `str`, `bool`, the integer types and the
//! methods `to_string` and `to_owned`.
//!
//! A `use super::*` at the root of the owner's file takes names from the file
//! that mounts it, so that file is read by the same rule, and so on upwards. An
//! item-level macro call may declare any of the names, and its expansion is not
//! read, so it leaves the owner unread. A call inside a `#[cfg(test)]` module
//! declares nothing the owner sees.

use super::super::{
    mask_comments_and_strings, source_binds_type_name, source_declares_module_named,
    source_keeps_integer_names,
};
use crate::analysis::facts::{FunctionSummary, RustIndex, SourceRoleProvenanceEdgeKind};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode,
    ast::{self, HasAttrs},
};
use std::path::Path;

/// The conversions a trait of the workspace can answer before the standard one.
const CONVERSIONS: [&str; 2] = ["to_string", "to_owned"];

pub(super) fn keep_their_meaning(owner: &FunctionSummary, index: &RustIndex) -> bool {
    let memos = &index.call_identity_memos;
    let key = format!("entered_exit_names:{}", owner.file.display());
    memos.memo_flag(key, || file_keeps_names(&owner.file, index))
        && !index
            .functions()
            .iter()
            .any(|function| CONVERSIONS.contains(&function.name.trim_start_matches("r#")))
        && !memos.memo_flag("entered_exit_macro_conversions".to_string(), || {
            index
                .files()
                .iter()
                .any(|(path, facts)| macro_declares_conversion(path, &facts.source, index))
        })
}

fn file_keeps_names(file: &Path, index: &RustIndex) -> bool {
    let files = index.files();
    let Some(facts) = files.get(file) else {
        return false;
    };
    let chain = &facts.role_provenance;
    if chain.earliest_unresolved_reason.is_some()
        || chain
            .edges
            .iter()
            .any(|edge| edge.kind != SourceRoleProvenanceEdgeKind::Module || edge.block_level)
    {
        return false;
    }
    // From the owner's file up through each file a root glob opens.
    let mut parents = chain.edges.iter().rev().map(|edge| edge.parent.as_path());
    let mut current = file;
    loop {
        let Some(facts) = files.get(current) else {
            return false;
        };
        let source = &facts.source;
        let Some(tree) = index
            .source_syntax
            .get(index, current)
            .and_then(|snapshot| snapshot.tree())
        else {
            return false;
        };
        if !source_keeps_integer_names(source)
            || source_declares_module_named(source, "String")
            || ["bool", "str", "String"]
                .iter()
                .any(|name| source_binds_type_name(source, name))
            || item_macro_calls(tree.syntax()).any(|call| !in_test_module(&call))
        {
            return false;
        }
        let root_glob = tree
            .syntax()
            .children()
            .filter_map(ast::Use::cast)
            .any(|item| item.syntax().text().contains_char('*'));
        if !root_glob {
            return true;
        }
        let Some(parent) = parents.next() else {
            return false;
        };
        current = parent;
    }
}

/// Whether the owner's file, and each file a root `use super::*` opens, imports
/// from the standard library alone. A trait from anywhere else may bring its
/// own `to_string`, and a dependency's source is not read.
pub(super) fn only_standard_imports(owner: &FunctionSummary, index: &RustIndex) -> bool {
    let key = format!("entered_exit_imports:{}", owner.file.display());
    index
        .call_identity_memos
        .memo_flag(key, || file_imports_are_standard(&owner.file, index))
}

fn file_imports_are_standard(file: &Path, index: &RustIndex) -> bool {
    let files = index.files();
    let Some(facts) = files.get(file) else {
        return false;
    };
    let edges = facts.role_provenance.edges.iter().rev();
    let mut parents = edges.map(|edge| edge.parent.as_path());
    let mut current = file;
    loop {
        let Some(tree) = index
            .source_syntax
            .get(index, current)
            .and_then(|snapshot| snapshot.tree())
        else {
            return false;
        };
        let mut opens_parent = false;
        for item in tree.syntax().descendants().filter_map(ast::Use::cast) {
            if in_test_module(item.syntax()) {
                continue;
            }
            let path: String = item
                .use_tree()
                .map(|tree| tree.syntax().text().to_string())
                .unwrap_or_default()
                .split_whitespace()
                .collect();
            if path == "super::*" {
                opens_parent |= item
                    .syntax()
                    .parent()
                    .is_some_and(|parent| parent.kind() == SyntaxKind::SOURCE_FILE);
            } else if !["std::", "core::", "alloc::"]
                .iter()
                .any(|root| path.trim_start_matches("::").starts_with(root))
            {
                return false;
            }
        }
        if !opens_parent {
            return true;
        }
        let Some(parent) = parents.next() else {
            return false;
        };
        current = parent;
    }
}

/// The macro calls that stand where items do.
fn item_macro_calls(root: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> {
    root.descendants().filter(|node| {
        ast::MacroCall::can_cast(node.kind())
            && node.parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST
                )
            })
    })
}

fn in_test_module(node: &SyntaxNode) -> bool {
    node.ancestors()
        .filter_map(ast::Module::cast)
        .flat_map(|module| module.attrs().collect::<Vec<_>>())
        .any(|attribute| {
            crate::analysis::facts::cfg_predicates::attribute_is_plain_test_gate(
                &attribute.syntax().text().to_string(),
            )
        })
}

/// Whether a macro of this file may declare one of [`CONVERSIONS`]: a
/// definition that spells `fn to_string`, or an item-level call handed the
/// name (`declare!(to_string)`).
fn macro_declares_conversion(path: &Path, source: &str, index: &RustIndex) -> bool {
    let in_word = |c: char| c == '_' || c.is_alphanumeric();
    // What stands before each whole-word mention that is no method call and no
    // path. Most files have none.
    let before_mentions = |text: &str| -> Vec<String> {
        CONVERSIONS
            .iter()
            .flat_map(|name| {
                text.match_indices(name)
                    .map(|(at, _)| (at, at + name.len()))
            })
            .filter(|(at, end)| {
                !text[..*at].ends_with(in_word) && !text[*end..].starts_with(in_word)
            })
            .map(|(at, _)| text[..at].trim_end().trim_end_matches("r#").trim_end())
            .filter(|before| !before.ends_with(['.', ':', '`', '"']))
            .map(|before| before.chars().rev().take(3).collect())
            .collect()
    };
    if before_mentions(source).is_empty() {
        return false;
    }
    let mentions = before_mentions(&mask_comments_and_strings(source));
    if mentions.is_empty() {
        return false;
    }
    mentions.iter().any(|reversed| {
        reversed
            .strip_prefix("nf")
            .is_some_and(|rest| !rest.starts_with(in_word))
    }) || index
        .source_syntax
        .get(index, path)
        .and_then(|snapshot| snapshot.tree())
        .is_none_or(|tree| {
            item_macro_calls(tree.syntax()).any(|call| {
                let text = mask_comments_and_strings(&call.text().to_string());
                !before_mentions(&text).is_empty()
            })
        })
}
