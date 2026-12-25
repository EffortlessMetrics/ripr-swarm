//! #20212: the functions the root package's library re-exports under
//! another name (`pub use price as cost;`), so a test's plain
//! `use demo::cost;` import can be read as the import of `demo::price`.
//!
//! Read narrowly, and only from the root package's `src/lib.rs`. A leaf
//! counts when it is a top-level, plainly `pub`, attribute-free `use` of
//! one function defined at the root of the same file (`price`,
//! `self::price` or `crate::price`), renamed to a name nothing else at the
//! root binds: no other `use` leaf, item or module of that name, and no
//! glob `use` (which could bring another item of the name). Anything else
//! leaves the test's calls as they are spelled.

use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, HasAttrs, HasModuleItem, HasName, HasVisibility};
use std::collections::BTreeMap;

/// Re-exported name to the root function it renames.
pub(super) fn root_reexport_renames(source: &str) -> BTreeMap<String, String> {
    let mut renames = BTreeMap::new();
    let Some(parse) = parse_clean_source_file(source) else {
        return renames;
    };
    let tree = parse.tree();
    let mut root_fns: Vec<String> = Vec::new();
    // Every name the root binds, with how many times.
    let mut bound: BTreeMap<String, usize> = BTreeMap::new();
    let mut candidates: Vec<(String, String)> = Vec::new();
    for item in tree.items() {
        let name = match &item {
            ast::Item::Fn(function) => function.name(),
            ast::Item::Struct(item) => item.name(),
            ast::Item::Enum(item) => item.name(),
            ast::Item::Union(item) => item.name(),
            ast::Item::Const(item) => item.name(),
            ast::Item::Static(item) => item.name(),
            ast::Item::Module(item) => item.name(),
            ast::Item::Trait(item) => item.name(),
            ast::Item::TypeAlias(item) => item.name(),
            ast::Item::MacroRules(item) => item.name(),
            ast::Item::ExternCrate(_) => return BTreeMap::new(),
            ast::Item::Use(use_item) => {
                let Some(tree) = use_item.use_tree() else {
                    return BTreeMap::new();
                };
                let mut leaves = Vec::new();
                if !use_leaves(&tree, &mut leaves) {
                    return BTreeMap::new();
                }
                let plain = use_item
                    .visibility()
                    .is_some_and(|visibility| visibility.syntax().text() == "pub")
                    && use_item.attrs().next().is_none();
                for (leaf_bound, original) in leaves {
                    *bound.entry(leaf_bound.clone()).or_default() += 1;
                    if let (true, Some(original)) = (plain, original) {
                        candidates.push((leaf_bound, original));
                    }
                }
                None
            }
            _ => None,
        };
        if let Some(name) = name {
            let text = name.text().trim_start_matches("r#").to_string();
            if matches!(item, ast::Item::Fn(_)) {
                root_fns.push(text.clone());
            }
            *bound.entry(text).or_default() += 1;
        }
    }
    for (name, original) in candidates {
        if bound.get(&name) == Some(&1)
            && root_fns
                .iter()
                .filter(|function| **function == original)
                .count()
                == 1
        {
            renames.insert(name, original);
        }
    }
    renames
}

/// The leaves of a `use` tree as (bound name, renamed root function). The
/// function is `Some` only for `price as cost`, `self::price as cost` or
/// `crate::price as cost`, counting any `{..}` group prefix, so
/// `other::{price as cost}` names no root function. `false` for a glob.
fn use_leaves(tree: &ast::UseTree, out: &mut Vec<(String, Option<String>)>) -> bool {
    tree_leaves(tree, &[], false, out)
}

fn tree_leaves(
    tree: &ast::UseTree,
    prefix: &[String],
    anchored: bool,
    out: &mut Vec<(String, Option<String>)>,
) -> bool {
    if tree.star_token().is_some() {
        return false;
    }
    let mut full = prefix.to_vec();
    // `::demo::..` names an external crate, never the root.
    let mut anchored = anchored || (tree.path().is_none() && tree.coloncolon_token().is_some());
    if let Some(path) = tree.path() {
        anchored |= path
            .first_segment()
            .is_some_and(|segment| segment.coloncolon_token().is_some());
        for segment in path.segments() {
            let Some(name) = segment.name_ref() else {
                return false;
            };
            full.push(name.text().trim_start_matches("r#").to_string());
        }
    }
    if let Some(list) = tree.use_tree_list() {
        return list
            .use_trees()
            .all(|inner| tree_leaves(&inner, &full, anchored, out));
    }
    // `{self}` binds the group's own last name.
    if full.last().is_some_and(|last| last == "self") && full.len() > 1 {
        full.pop();
    }
    let Some(last) = full.last().cloned() else {
        return false;
    };
    match tree.rename() {
        Some(rename) => {
            let Some(name) = rename.name() else {
                // `as _` binds nothing.
                return true;
            };
            let original = match full.as_slice() {
                _ if anchored => None,
                [original] => Some(original.clone()),
                [first, original] if first == "self" || first == "crate" => Some(original.clone()),
                _ => None,
            };
            out.push((name.text().trim_start_matches("r#").to_string(), original));
        }
        None => out.push((last, None)),
    }
    true
}
