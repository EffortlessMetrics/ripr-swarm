//! A test module's `use` that names the workspace's only tuple-struct
//! constructor (`#18914`, `#21219`).
//!
//! The bare-head receiver readers (`Name(..).method()`, `let r = Name(..);`)
//! refuse any enclosing-module `use` that binds the head, because the import
//! may bring in a free function of that name instead of the tuple struct's
//! constructor. Two import shapes provably cannot:
//!
//! - `super::Name` from an inline module that is a direct item of the file
//!   root, when that root declares the tuple struct `Name` (#18914). The
//!   root's value namespace then holds the constructor, and Rust rejects a
//!   second value `Name` there (E0428).
//! - A crate-local `use` (`crate::`, `super::`, `self::`) that binds `Name`
//!   without renaming it to a foreign item, when the workspace holds exactly
//!   one tuple struct `Name` and nothing else may give the name a different
//!   value meaning (`#21219`: `use crate::enc::E`, `use crate::E`,
//!   `use crate::enc::*`, `use super::{E}`). External-crate paths stay refused.

use crate::analysis::classify::owner_pin::whole_word_offsets;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::FunctionContainer;
use crate::analysis::rust_index::{RustIndex, TestSummary};
use ra_ap_syntax::{AstNode, ast, ast::HasModuleItem, ast::HasName};

/// Whether `item` binds `name` only as the workspace's unique tuple-struct
/// constructor: the `#18914` `super::name` shape, or a crate-local `use` that
/// does not rename a foreign item to `name`, when
/// [`workspace_tuple_constructor_name_is_unique`] holds.
pub(super) fn import_may_bind_unique_tuple_constructor(
    item: &ast::Use,
    name: &str,
    index: Option<&RustIndex>,
) -> bool {
    if imports_parent_tuple_struct(item, name) {
        return true;
    }
    let Some(index) = index else {
        return false;
    };
    if !use_item_binds_name(item, name)
        || use_item_renames_foreign_to(item, name)
        || !use_item_only_crate_local_roots(item)
    {
        return false;
    }
    workspace_tuple_constructor_name_is_unique(name, index)
}

/// Whether the workspace has one tuple struct `name` and no other item may
/// supply the name in the value namespace (#21219).
pub(super) fn workspace_tuple_constructor_name_is_unique(name: &str, index: &RustIndex) -> bool {
    index
        .call_identity_memos
        .memo_flag(format!("tuple_ctor_head_unique:{name}"), || {
            workspace_tuple_constructor_name_is_unique_uncached(name, index)
        })
}

fn workspace_tuple_constructor_name_is_unique_uncached(name: &str, index: &RustIndex) -> bool {
    let name = name.trim_start_matches("r#");
    if name.is_empty() {
        return false;
    }
    if index
        .package_scope
        .as_deref()
        .is_some_and(|scope| scope.may_declare(name, index))
    {
        return false;
    }
    if super::super::owner_pin::workspace_type_name_count(name, index) != 1 {
        return false;
    }
    let mut tuple_decls = 0usize;
    for facts in index.files().values() {
        let masked = mask_comments_and_strings(&facts.source);
        for offset in whole_word_offsets(&masked, "struct") {
            if declares_tuple_struct_at(&masked, offset, name) {
                tuple_decls += 1;
            }
        }
    }
    if tuple_decls != 1 {
        return false;
    }
    if workspace_declares_free_function_named(name, index)
        || workspace_declares_const_or_static_named(name, index)
        || workspace_foreign_rename_binds(name, index)
        || workspace_declares_enum_variant_named(name, index)
    {
        return false;
    }
    true
}

/// Whether `masked` declares `struct name(..)` at a `struct` keyword offset.
fn declares_tuple_struct_at(masked: &str, struct_offset: usize, name: &str) -> bool {
    let rest = masked[struct_offset + "struct".len()..].trim_start();
    strip_item_name(rest, name).is_some_and(|after| after.trim_start().starts_with('('))
}

fn strip_item_name<'a>(rest: &'a str, name: &str) -> Option<&'a str> {
    let rest = rest.trim_start_matches("r#");
    let after = rest.strip_prefix(name)?;
    if after.starts_with(|character: char| {
        crate::analysis::is_name_letter(character) || character == '_'
    }) {
        return None;
    }
    Some(after)
}

fn workspace_declares_free_function_named(name: &str, index: &RustIndex) -> bool {
    index
        .call_identity_memos
        .function_positions_named(index, name)
        .iter()
        .filter_map(|&position| index.functions().get(position))
        .any(|function| {
            function.name.trim_start_matches("r#") == name
                && matches!(function.item.container, FunctionContainer::Free)
                && !function.item.has_self_param
        })
}

fn workspace_declares_const_or_static_named(name: &str, index: &RustIndex) -> bool {
    index
        .files()
        .values()
        .any(|facts| super::declares_value_named(&facts.source, name))
}

fn workspace_declares_enum_variant_named(name: &str, index: &RustIndex) -> bool {
    let name = name.trim_start_matches("r#");
    index.files().values().any(|facts| {
        let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&facts.source) else {
            return false;
        };
        parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Variant::cast)
            .any(|variant| {
                variant
                    .name()
                    .is_some_and(|bound| bound.text().trim_start_matches("r#") == name)
            })
    })
}

fn workspace_foreign_rename_binds(name: &str, index: &RustIndex) -> bool {
    let plain = |text: &str| text.trim_start_matches("r#").to_string();
    let name = name.trim_start_matches("r#");
    index.files().values().any(|facts| {
        super::super::reveal::flattened_use_paths(&facts.source)
            .iter()
            .any(|import| {
                let alias = import.alias.as_deref().map(plain);
                let leaf = import
                    .path
                    .rsplit("::")
                    .next()
                    .map(plain)
                    .unwrap_or_default();
                alias.as_deref() == Some(name) && leaf != name
            })
    })
}

/// Like [`super::use_item_binds`], duplicated so this module stays the
/// authority for tuple-constructor import shapes.
fn use_item_binds_name(item: &ast::Use, name: &str) -> bool {
    let bare = |text: String| text.trim_start_matches("r#") == name;
    item.syntax().descendants().any(|node| {
        ast::UseTree::cast(node.clone()).is_some_and(|tree| tree.star_token().is_some())
            || ast::NameRef::cast(node.clone()).is_some_and(|bound| bare(bound.text().to_string()))
            || ast::Name::cast(node).is_some_and(|bound| bare(bound.text().to_string()))
    })
}

/// Whether every path in `item` is rooted at `crate`, `self`, or `super`.
fn use_item_only_crate_local_roots(item: &ast::Use) -> bool {
    let imports = super::super::reveal::flattened_use_paths(&item.syntax().text().to_string());
    !imports.is_empty()
        && imports.iter().all(|import| {
            let path = import.path.split_whitespace().collect::<String>();
            let first = path
                .split("::")
                .next()
                .unwrap_or("")
                .trim_start_matches("r#");
            matches!(first, "crate" | "self" | "super")
        })
}

/// Whether `item` binds `name` through `as` from a path whose last segment is
/// not `name` (`use other::X as name`).
fn use_item_renames_foreign_to(item: &ast::Use, name: &str) -> bool {
    let bare = |text: &str| text.trim_start_matches("r#") == name;
    item.syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .any(|leaf| {
            if leaf.use_tree_list().is_some() {
                return false;
            }
            let Some(renamed) = leaf.rename().and_then(|rename| rename.name()) else {
                return false;
            };
            if !bare(renamed.text()) {
                return false;
            }
            leaf.path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_some_and(|segment| !bare(segment.text()))
        })
}

pub(super) fn imports_parent_tuple_struct(item: &ast::Use, name: &str) -> bool {
    let Some(tree) = item.use_tree() else {
        return false;
    };
    if item
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .any(|tree| tree.star_token().is_some())
    {
        return false;
    }
    let Some(leaf) = sole_super_leaf(&tree, name) else {
        return false;
    };
    if leaf.rename().is_some() || leaf.use_tree_list().is_some() {
        return false;
    }
    parent_root_declares_tuple_struct(item, name)
}

/// The one leaf of `tree` that binds `name`, when its whole path is
/// `super::name`. A leaf is the bound name a `use` introduces; any other leaf
/// that mentions `name` (a rename to it, a deeper path) declines.
fn sole_super_leaf(tree: &ast::UseTree, name: &str) -> Option<ast::UseTree> {
    let bare = |text: &str| text.trim_start_matches("r#") == name;
    let mut found = None;
    for node in tree.syntax().descendants() {
        let Some(candidate) = ast::UseTree::cast(node) else {
            continue;
        };
        if candidate.use_tree_list().is_some() {
            continue;
        }
        let renamed_to_name = candidate
            .rename()
            .and_then(|rename| rename.name())
            .is_some_and(|bound| bare(bound.text()));
        let last_segment_is_name = candidate
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|segment| bare(segment.text()));
        if !renamed_to_name && !last_segment_is_name {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(candidate);
    }
    let leaf = found?;
    (full_path_text(&leaf)? == format!("super::{name}")).then_some(leaf)
}

/// The leaf's path with every enclosing group prefix prepended, whitespace
/// and raw prefixes removed (`use super::{A, B}` gives `super::B` for the
/// `B` leaf).
fn full_path_text(leaf: &ast::UseTree) -> Option<String> {
    let mut segments = vec![compact(&leaf.path()?.syntax().text().to_string())];
    let mut node = leaf.syntax().parent();
    while let Some(current) = node {
        if let Some(group_owner) = ast::UseTreeList::cast(current.clone())
            .and_then(|list| list.syntax().parent())
            .and_then(ast::UseTree::cast)
        {
            segments.push(compact(&group_owner.path()?.syntax().text().to_string()));
            node = group_owner.syntax().parent();
            continue;
        }
        if ast::Use::can_cast(current.kind()) {
            break;
        }
        node = current.parent();
    }
    segments.reverse();
    Some(segments.join("::"))
}

/// `text` without whitespace, and without the raw-identifier prefix
/// (`r#Wrap` names `Wrap`).
fn compact(text: &str) -> String {
    text.split_whitespace()
        .collect::<String>()
        .replace("r#", "")
}

/// Whether the `use` sits directly in an inline module that is itself a
/// direct item of the file root, and that root declares a tuple struct named
/// `name`.
fn parent_root_declares_tuple_struct(item: &ast::Use, name: &str) -> bool {
    let Some(module) = item
        .syntax()
        .parent()
        .and_then(ast::ItemList::cast)
        .and_then(|list| list.syntax().parent())
        .and_then(ast::Module::cast)
    else {
        return false;
    };
    let Some(root) = module.syntax().parent().and_then(ast::SourceFile::cast) else {
        return false;
    };
    root.items().any(|root_item| {
        let ast::Item::Struct(declared) = root_item else {
            return false;
        };
        declared
            .name()
            .is_some_and(|declared_name| declared_name.text().trim_start_matches("r#") == name)
            && matches!(
                declared.field_list(),
                Some(ast::FieldList::TupleFieldList(_))
            )
    })
}

/// Whether an enclosing module of the test imports `name` as the file root's
/// tuple struct through `use super::name;` (#18914). Fails closed (`true`)
/// when the test file's source or tree is missing.
pub(super) fn test_module_imports_parent_tuple_struct(
    index: &RustIndex,
    test: &TestSummary,
    name: &str,
) -> bool {
    let question = super::super::call_identity::TestModuleImport::ParentTupleStruct;
    index
        .call_identity_memos
        .test_module_import(test, name, question, || {
            match test_function_node(index, test) {
                Err(()) => true,
                Ok(None) => false,
                Ok(Some(function)) => function.syntax().ancestors().skip(1).any(|ancestor| {
                    ast::Module::cast(ancestor).is_some_and(|module| {
                        module.item_list().is_some_and(|list| {
                            list.syntax()
                                .children()
                                .filter_map(ast::Use::cast)
                                .any(|item| imports_parent_tuple_struct(&item, name))
                        })
                    })
                }),
            }
        })
}

/// [`super::test_module_rebinds_free_function`], asked once per test and name
/// (#8629): every receiver in a test asks it again, for each changed line.
pub(super) fn rebinds_free_function(index: &RustIndex, test: &TestSummary, name: &str) -> bool {
    let question = crate::analysis::classify::call_identity::TestModuleImport::RebindsFreeFunction;
    index
        .call_identity_memos
        .test_module_import(test, name, question, || {
            super::test_module_rebinds_free_function(index, test, name)
        })
}

/// The test's own `fn` node in its indexed file: `Err` when the file's source
/// or syntax tree is missing, `Ok(None)` when no single `fn` of the test's
/// name starts on its start line.
pub(super) fn test_function_node(
    index: &RustIndex,
    test: &TestSummary,
) -> Result<Option<ast::Fn>, ()> {
    let source = index
        .files()
        .get(&test.file)
        .map(|facts| facts.data().source.clone())
        .ok_or(())?;
    let tree = index
        .source_syntax
        .get(index, &test.file)
        .and_then(|s| s.tree())
        .ok_or(())?;
    let line_of = |offset: ra_ap_syntax::TextSize| {
        source
            .get(..usize::from(offset))
            .map(|before| 1 + before.bytes().filter(|byte| *byte == b'\n').count())
    };
    let mut candidates = tree
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function
                .name()
                .is_some_and(|bound| bound.text() == test.name)
                && function.fn_token().is_some_and(|token| {
                    line_of(token.text_range().start()) == Some(test.start_line)
                })
        });
    Ok(match (candidates.next(), candidates.next()) {
        (Some(function), None) => Some(function),
        _ => None,
    })
}

#[cfg(test)]
mod tests;
