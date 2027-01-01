//! The production declarations whose text one diff changes (#20854).
//!
//! A test that expects `want()` or `WANT` compares with whatever the new code
//! says. When the same diff changes that declaration, the expected value may
//! have moved together with the changed behavior. This module names what
//! moved, by comparing every changed file's declarations with the same names
//! in its old text. A name found on one side only is an addition or a removal,
//! not a move. Test files and `#[cfg(test)]` modules are left out: a test's
//! own expected value is what the test asks for.

use super::base_owner::{is_cfg_test, use_leaf_path};
use super::{ChangedFile, reconstruct_old_source};
use ra_ap_syntax::{
    AstNode, NodeOrToken, SyntaxKind, SyntaxNode,
    ast::{self, HasAttrs, HasModuleItem, HasName, HasVisibility},
};
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    /// A module-level `const`, `static`, `fn`, `type` or `pub use` name.
    Item(String),
    /// `name!`.
    Macro(String),
    /// A `fn` or `const` of `impl Type`.
    Associated(String, String),
    /// A default `fn` or `const` of any trait.
    TraitDefault(String),
    /// One trait `Type` implements (`PartialEq`, `From`, ..).
    Implements(String, String),
    /// A private `use` name.
    PrivateImport(String),
}

type Declarations = BTreeMap<Key, BTreeSet<String>>;

/// Names declared before and after the diff with a different text.
#[derive(Clone, Debug, Default)]
pub(crate) struct MovedDeclarations {
    keys: BTreeSet<Key>,
}

impl MovedDeclarations {
    /// Read every file of `changed`, one that only adds or only removes lines
    /// too: a line inserted into `want` moves `want`. `source` answers a file's
    /// new text. A new file, or one with a side that does not parse cleanly,
    /// names nothing. Each file is read on its own, on every core.
    pub(crate) fn read<'a, S: AsRef<str>>(
        changed: impl IntoIterator<Item = &'a ChangedFile>,
        source: impl Fn(&std::path::Path) -> Option<S> + Sync,
    ) -> Self {
        let files: Vec<&ChangedFile> = changed.into_iter().collect();
        let keys = files
            .into_par_iter()
            .flat_map_iter(|file| Self::of_file(file, &source))
            .collect();
        Self { keys }
    }

    /// What one file moves.
    fn of_file<S: AsRef<str>>(
        file: &ChangedFile,
        source: &impl Fn(&std::path::Path) -> Option<S>,
    ) -> BTreeSet<Key> {
        let mut keys = BTreeSet::new();
        if file.added_lines.is_empty() && file.removed_lines.is_empty()
            || file.path.extension().is_none_or(|kind| kind != "rs")
            || crate::analysis::rust_index::is_test_file(&file.path)
        {
            return keys;
        }
        let Some(new) = source(&file.path) else {
            return keys;
        };
        let Some((old_root, new_root)) = reconstruct_old_source(new.as_ref(), file)
            .filter(|old| !old.trim().is_empty())
            .and_then(|old| Some((clean_root(&old)?, clean_root(new.as_ref())?)))
        else {
            return keys;
        };
        let (old, new) = (declarations(&old_root), declarations(&new_root));
        let moved: BTreeSet<Key> = old
            .iter()
            .filter(|(key, before)| new.get(*key).is_some_and(|after| !before.is_subset(after)))
            .map(|(key, _)| key.clone())
            .collect();
        // `use a as src;` changed to `use b as src;` behind an unchanged
        // `pub use src::E;` moves `E`.
        for (key, paths) in &new {
            let through_moved_import = paths.iter().any(|path| {
                path.strip_prefix("use ")
                    .and_then(|path| path.split("::").next())
                    .is_some_and(|root| moved.contains(&Key::PrivateImport(root.to_string())))
            });
            if matches!(key, Key::Item(_)) && through_moved_import {
                keys.insert(key.clone());
            }
        }
        keys.extend(
            moved
                .into_iter()
                .filter(|key| !matches!(key, Key::PrivateImport(_))),
        );
        keys
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Whether the module-level name `name` moved.
    pub(crate) fn item(&self, name: &str) -> bool {
        self.keys.contains(&Key::Item(name.to_string()))
    }

    /// Whether the macro `name!` moved.
    pub(crate) fn macro_rules(&self, name: &str) -> bool {
        self.keys.contains(&Key::Macro(name.to_string()))
    }

    /// Whether what `ty::name` names may have moved: the item itself, a trait
    /// default of that name, the type an alias stands for, or the traits the
    /// type implements.
    pub(crate) fn associated(&self, ty: &str, name: &str) -> bool {
        self.item(ty)
            || [
                Key::Associated(ty.to_string(), name.to_string()),
                Key::TraitDefault(name.to_string()),
            ]
            .iter()
            .any(|key| self.keys.contains(key))
            || self.equality_impl_moved(ty)
    }

    /// Whether the diff changes an `impl` that can alter `==` on `ty`
    /// (`PartialEq`, `Eq`).
    fn equality_impl_moved(&self, ty: &str) -> bool {
        self.keys.iter().any(|key| {
            matches!(key, Key::Implements(implemented, trait_path) if implemented == ty && equality_affecting_trait(trait_path))
        })
    }
}

/// Traits whose edited `impl` may change compared text for an exact error check.
fn equality_affecting_trait(trait_path: &str) -> bool {
    let compact: String = trait_path.chars().filter(|c| !c.is_whitespace()).collect();
    let without_generics = strip_generic_angle_brackets(&compact);
    let name = without_generics
        .rsplit("::")
        .next()
        .unwrap_or(without_generics.as_str());
    matches!(name, "PartialEq" | "Eq")
}

/// Stable `Implements` key for equality traits: `PartialEq`, not `std::cmp::PartialEq`.
fn impl_trait_key(trait_path: &str) -> String {
    canonical_equality_trait_key(trait_path)
        .unwrap_or_else(|| trait_path.chars().filter(|c| !c.is_whitespace()).collect())
}

fn canonical_equality_trait_key(trait_path: &str) -> Option<String> {
    if !equality_affecting_trait(trait_path) {
        return None;
    }
    let compact: String = trait_path.chars().filter(|c| !c.is_whitespace()).collect();
    let without_generics = strip_generic_angle_brackets(&compact);
    let name = without_generics.rsplit("::").next()?;
    let suffix = generic_angle_contents(&compact);
    Some(match suffix {
        Some(args) => format!("{name}<{args}>"),
        None => name.to_string(),
    })
}

fn generic_angle_contents(compact: &str) -> Option<&str> {
    let open = compact.find('<')?;
    let close = compact.rfind('>')?;
    (open < close).then(|| &compact[open + 1..close])
}

fn strip_generic_angle_brackets(path: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for ch in path.chars() {
        match ch {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

fn clean_root(source: &str) -> Option<ast::SourceFile> {
    crate::analysis::syntax::parse_clean_source_file(source).map(|parse| parse.tree())
}

fn declarations(root: &ast::SourceFile) -> Declarations {
    let mut found = Declarations::new();
    collect(root.items(), &mut found);
    found
}

fn collect(items: impl Iterator<Item = ast::Item>, found: &mut Declarations) {
    for item in items {
        if item.attrs().any(|attr| is_cfg_test(&attr)) {
            continue;
        }
        match item {
            ast::Item::Module(module) => {
                if let Some(list) = module.item_list() {
                    collect(list.items(), found);
                }
            }
            ast::Item::Const(item) => add(found, Key::Item, item.name(), item.body()),
            ast::Item::Static(item) => add(found, Key::Item, item.name(), item.body()),
            ast::Item::Fn(item) => add(found, Key::Item, item.name(), Some(item)),
            ast::Item::TypeAlias(item) => add(found, Key::Item, item.name(), item.ty()),
            ast::Item::MacroRules(rules) => {
                let text = tokens(rules.syntax());
                // `macro_rules! k { () => { pub const E: u8 = 1; } }`
                for pair in text.windows(2) {
                    if let [keyword, name] = pair
                        && matches!(keyword.as_str(), "const" | "static")
                    {
                        insert(found, Key::Item(name.clone()), text.join(" "));
                    }
                }
                add(found, Key::Macro, rules.name(), Some(rules));
            }
            ast::Item::Use(item) => imports(&item, found),
            ast::Item::Trait(item) => {
                let list = item.assoc_item_list();
                associated(list, &|name| Key::TraitDefault(name), found);
            }
            ast::Item::Impl(item) => {
                let Some(ty) = item.self_ty().as_ref().and_then(last_type_name) else {
                    continue;
                };
                if let Some(implemented) = item.trait_() {
                    let trait_path = tokens(implemented.syntax()).join(" ");
                    let trait_key = impl_trait_key(&trait_path);
                    insert(
                        found,
                        Key::Implements(ty.clone(), trait_key),
                        tokens(item.syntax()).join(" "),
                    );
                }
                let key = |name| Key::Associated(ty.clone(), name);
                associated(item.assoc_item_list(), &key, found);
            }
            _ => {}
        }
    }
}

fn associated(
    list: Option<ast::AssocItemList>,
    key: &dyn Fn(String) -> Key,
    found: &mut Declarations,
) {
    for item in list.into_iter().flat_map(|list| list.assoc_items()) {
        match item {
            ast::AssocItem::Const(item) => add(found, key, item.name(), item.body()),
            ast::AssocItem::Fn(item) if item.body().is_some() => {
                add(found, key, item.name(), Some(item));
            }
            _ => {}
        }
    }
}

/// Every name a `use` binds, with the path it names. A re-exported type that
/// keeps its own name reads by that name alone, so moving its module is no
/// change.
fn imports(item: &ast::Use, found: &mut Declarations) {
    let public = item.visibility().is_some();
    let leaves = item
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|tree| tree.use_tree_list().is_none() && tree.star_token().is_none());
    for leaf in leaves {
        let path = use_leaf_path(&leaf);
        let Some(last) = path.last() else {
            continue;
        };
        let bound = match leaf.rename() {
            Some(rename) => match rename.name() {
                Some(name) => name.text().trim_start_matches("r#").to_string(),
                None => continue,
            },
            None => last.clone(),
        };
        if public {
            let type_name = last.starts_with(|c: char| c.is_ascii_uppercase())
                && last.contains(|c: char| c.is_ascii_lowercase());
            let text = if type_name {
                last.clone()
            } else {
                path.join("::")
            };
            insert(found, Key::Item(bound), format!("use {text}"));
        } else {
            insert(found, Key::PrivateImport(bound), path.join("::"));
        }
    }
}

fn add(
    found: &mut Declarations,
    key: impl Fn(String) -> Key,
    name: Option<ast::Name>,
    value: Option<impl AstNode>,
) {
    if let (Some(name), Some(value)) = (name, value) {
        let name = name.text().trim_start_matches("r#").to_string();
        insert(found, key(name), tokens(value.syntax()).join(" "));
    }
}

fn insert(found: &mut Declarations, key: Key, text: String) {
    found.entry(key).or_default().insert(text);
}

/// The last name of a path type (`Quota` in `crate::Quota<T>`).
fn last_type_name(ty: &ast::Type) -> Option<String> {
    let ast::Type::PathType(path) = ty else {
        return None;
    };
    let name = path.path()?.segment()?.name_ref()?;
    Some(name.text().trim_start_matches("r#").to_string())
}

/// The tokens of `node` without attributes, visibility, comments and layout.
fn tokens(node: &SyntaxNode) -> Vec<String> {
    node.descendants_with_tokens()
        .filter_map(NodeOrToken::into_token)
        .filter(|token| !token.kind().is_trivia())
        .filter(|token| {
            !token
                .parent_ancestors()
                .take_while(|parent| parent != node)
                .any(|parent| matches!(parent.kind(), SyntaxKind::ATTR | SyntaxKind::VISIBILITY))
        })
        .map(|token| token.text().to_string())
        .collect()
}

#[cfg(test)]
mod tests;
