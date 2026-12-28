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
    source_keeps_integer_names, whole_word_offsets,
};
use crate::analysis::classify::ChangedRustFiles;
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::facts::{FunctionSummary, RustIndex, SourceRoleProvenanceEdgeKind};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode,
    ast::{self, HasAttrs},
};
use std::borrow::Cow;
use std::path::Path;

/// A file's text and its syntax, on the side of the diff being read.
type SideText<'a> = (Cow<'a, str>, SyntaxNode);

/// The conversions a trait of the workspace can answer before the standard one.
const CONVERSIONS: [&str; 2] = ["to_string", "to_owned"];

pub(super) fn keep_their_meaning(owner: &FunctionSummary, index: &RustIndex) -> bool {
    let memos = &index.call_identity_memos;
    let key = format!("entered_exit_names:{}", owner.file.display());
    memos.memo_flag(key, || {
        file_keeps_names(&owner.file, index, &|file| new_text(file, index))
    }) && !index
        .functions()
        .iter()
        .any(|function| CONVERSIONS.contains(&function.name.trim_start_matches("r#")))
        && !memos.memo_flag("entered_exit_macro_conversions".to_string(), || {
            index.files().iter().any(|(path, facts)| {
                macro_declares_conversion(&facts.source, || Some(new_text(path, index)?.1))
            })
        })
}

fn new_text<'a>(file: &Path, index: &'a RustIndex) -> Option<SideText<'a>> {
    let facts = index.files().get(file)?;
    let snapshot = index.source_syntax.get(index, file)?;
    let source: &'a str = &facts.data().source;
    Some((Cow::Borrowed(source), snapshot.tree()?.syntax().clone()))
}

fn file_keeps_names<'a>(
    file: &Path,
    index: &RustIndex,
    text: &dyn Fn(&Path) -> Option<SideText<'a>>,
) -> bool {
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
        let Some((source, tree)) = text(current) else {
            return false;
        };
        let source = source.as_ref();
        if !source_keeps_integer_names(source)
            || source_declares_module_named(source, "String")
            || ["bool", "str", "String"]
                .iter()
                .any(|name| source_binds_type_name(source, name))
            || item_macro_calls(&tree).any(|call| !in_test_module(&call))
        {
            return false;
        }
        let root_glob = tree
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

/// What the names mean on the diff's old side, where the old version of the
/// owner runs: `None` when one of them may have had another meaning there, else
/// whether only the standard library was imported.
///
/// The index reads new files alone, so each changed file is read again in its
/// old text: a definition can go with its line, or stay in a comment or a module
/// the diff puts around it.
pub(super) fn old_side(
    owner: &FunctionSummary,
    index: &RustIndex,
    changed: &ChangedRustFiles,
) -> Option<bool> {
    let memos = &index.call_identity_memos;
    let changed = changed.changed();
    let old_text = |file: &Path| -> Option<SideText<'_>> {
        let Some(changed) = changed.iter().find(|changed| changed.path == file) else {
            return new_text(file, index);
        };
        let source = reconstruct_old_source(&index.files().get(file)?.source, changed)?;
        let tree = parse_clean_source_file(&source)?.tree().syntax().clone();
        Some((Cow::Owned(source), tree))
    };
    let redefined = || {
        changed
            .iter()
            .filter(|file| file.path.extension().is_some_and(|kind| kind == "rs"))
            .any(|file| {
                old_text(&file.path).is_none_or(|(source, tree)| {
                    may_bind_format(&source, &tree)
                        || removes_macro_scope(file)
                        || macro_declares_conversion(&source, || Some(tree))
                })
            })
    };
    let file = &owner.file;
    let key = |question: &str| format!("entered_exit_old_{question}:{}", file.display());
    (!memos.memo_flag("entered_exit_old_definitions".to_string(), redefined)
        && memos.memo_flag(key("names"), || file_keeps_names(file, index, &old_text)))
    .then(|| {
        memos.memo_flag(key("imports"), || {
            file_imports_are_standard(file, index, &old_text)
        })
    })
}

/// Whether the file defines or imports a macro named `format`: a definition,
/// one that another macro writes or is handed the name for, or an import from
/// outside the standard library.
fn may_bind_format(source: &str, root: &SyntaxNode) -> bool {
    let names_it = |text: &str| {
        let masked = mask_comments_and_strings(text);
        whole_word_offsets(&masked, "format")
            .into_iter()
            .any(|at| !masked[at + "format".len()..].trim_start().starts_with('!'))
    };
    // The macro itself, or one its body writes.
    let defines_it = |text: &str| {
        let masked = mask_comments_and_strings(text);
        whole_word_offsets(&masked, "format").into_iter().any(|at| {
            let before = masked[..at].trim_end().trim_end_matches("r#").trim_end();
            before.ends_with('!') || before.ends_with("macro")
        })
    };
    names_it(source)
        && (item_macro_calls(root).any(|call| names_it(&call.text().to_string()))
            || root.descendants().any(|node| {
                let definition =
                    ast::MacroRules::can_cast(node.kind()) || ast::MacroDef::can_cast(node.kind());
                let import = ast::Use::cast(node.clone())
                    .and_then(|item| item.use_tree())
                    .map(|tree| tree.syntax().text().to_string());
                definition && defines_it(&node.text().to_string())
                    || import.is_some_and(|path| !is_standard(&path) && names_it(&path))
            }))
}

/// Whether the diff takes out a line that let macros of another crate or module
/// into scope by no name of theirs.
fn removes_macro_scope(file: &ChangedFile) -> bool {
    file.removed_lines.iter().any(|line| {
        ["macro_use", "extern crate", "no_implicit_prelude"]
            .iter()
            .any(|opener| line.text.contains(opener))
    })
}

fn is_standard(path: &str) -> bool {
    let path = path.trim_start_matches("::");
    ["std::", "core::", "alloc::"]
        .iter()
        .any(|root| path.starts_with(root))
}

/// Whether the owner's file, and each file a root `use super::*` opens, imports
/// from the standard library alone. A trait from anywhere else may bring its
/// own `to_string`, and a dependency's source is not read.
pub(super) fn only_standard_imports(owner: &FunctionSummary, index: &RustIndex) -> bool {
    let key = format!("entered_exit_imports:{}", owner.file.display());
    index.call_identity_memos.memo_flag(key, || {
        file_imports_are_standard(&owner.file, index, &|file| new_text(file, index))
    })
}

fn file_imports_are_standard<'a>(
    file: &Path,
    index: &RustIndex,
    text: &dyn Fn(&Path) -> Option<SideText<'a>>,
) -> bool {
    let files = index.files();
    let Some(facts) = files.get(file) else {
        return false;
    };
    let edges = facts.role_provenance.edges.iter().rev();
    let mut parents = edges.map(|edge| edge.parent.as_path());
    let mut current = file;
    loop {
        let Some((_, tree)) = text(current) else {
            return false;
        };
        let mut opens_parent = false;
        for item in tree.descendants().filter_map(ast::Use::cast) {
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
            } else if !is_standard(&path) {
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
fn macro_declares_conversion(source: &str, tree: impl FnOnce() -> Option<SyntaxNode>) -> bool {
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
    }) || tree().is_none_or(|tree| {
        item_macro_calls(&tree).any(|call| {
            let text = mask_comments_and_strings(&call.text().to_string());
            !before_mentions(&text).is_empty()
        })
    })
}
