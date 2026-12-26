//! #21350: whether the names a followed reading went through meant the same
//! before the diff.
//!
//! The reading finds the owner in the new files. A test written for the new
//! behavior tells the two versions apart only when it called the same
//! function in the old ones. A diff that also repoints `pub use tw::scale;`
//! to `pub use rates::scale;`, or loads `mod rates;` from another file, may
//! change what the test calls and leave its result as it was. So each module
//! on the way is read in the old file too, and the items there that can give
//! a followed name must be the same. The test's own side is read as the new
//! files have it: it is the new test that runs against either version.

use super::free_module_path::{direct_items, is_other_builtin_attribute};
use super::{FreeOwnerBinding, OwnerPinSyntax, composed_root, flattened_use_paths, strip_raw};
use crate::analysis::classify::related_tests::normalize_path;
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::facts::inert_attribute::{attribute_is_inert_builtin, builtin_derive_only};
use crate::analysis::rust_index::{RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasAttrs, HasVisibility},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The Rust files and manifests a diff edits.
#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct EditedFiles {
    /// Whether an edited file that is still there is always in `by_path`.
    complete: bool,
    /// Whether a manifest edit may give a crate name or a crate root to
    /// another file.
    manifest_moves_names: bool,
    by_path: Arc<BTreeMap<String, ChangedFile>>,
}

impl EditedFiles {
    pub(in crate::analysis) fn from_changed_files<'a>(
        files: impl IntoIterator<Item = &'a ChangedFile>,
        complete: bool,
    ) -> Self {
        let mut manifest_moves_names = false;
        let mut by_path = BTreeMap::new();
        for file in files {
            if file.path.ends_with("Cargo.toml") {
                manifest_moves_names |= manifest_edit_moves_names(file);
            } else if file
                .path
                .extension()
                .is_some_and(|extension| extension == "rs")
            {
                by_path.insert(normalize_path(&file.path), file.clone());
            }
        }
        Self {
            complete,
            manifest_moves_names,
            by_path: Arc::new(by_path),
        }
    }
}

/// A manifest the diff adds moves no name that was there before.
fn manifest_edit_moves_names(file: &ChangedFile) -> bool {
    file.added_lines.iter().all(|line| line.line != 1)
        && file
            .added_lines
            .iter()
            .chain(&file.removed_lines)
            .any(|line| {
                ["path", "package", "name", "edition", "[lib"]
                    .iter()
                    .any(|word| line.text.contains(word))
            })
}

/// The modules a followed walk looked a name up in, and those names. A walk
/// that gave up leaves its modules here too, which can only refuse more.
#[derive(Clone, Debug, Default)]
pub(super) struct FollowedRoute {
    modules: BTreeSet<(PathBuf, Vec<String>)>,
    names: BTreeSet<String>,
}

impl FreeOwnerBinding<'_> {
    pub(super) fn note_module(&self, file: &Path, stack: &[String]) {
        if self.follow {
            self.route
                .borrow_mut()
                .modules
                .insert((file.to_path_buf(), stack.to_vec()));
        }
    }

    pub(super) fn note_name(&self, name: &str) {
        if self.follow {
            self.route
                .borrow_mut()
                .names
                .insert(strip_raw(name).to_string());
        }
    }

    /// Whether the diff left every name on the route this binding followed
    /// for `test` as it was. An index without a diff has no old version.
    pub(super) fn route_is_unedited(
        &self,
        test: &TestSummary,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let Some(edited) = &syntax.edited_files else {
            return true;
        };
        if !edited.complete || edited.manifest_moves_names {
            return false;
        }
        if edited.by_path.is_empty() {
            return true;
        }
        let Some(FollowedRoute { modules, names }) = self.lookups(index, syntax) else {
            return false;
        };
        let owner_root = composed_root(self.owner_file, index);
        let test_root = composed_root(&test.file, index);
        modules.iter().all(|(file, stack)| {
            if test_root != owner_root && composed_root(file, index) == test_root {
                return true;
            }
            let Some(changed) = edited.by_path.get(&normalize_path(file)) else {
                return true;
            };
            let key = (file.clone(), stack.clone(), names.clone());
            if let Some(known) = syntax.path_memo.borrow().unedited_modules.get(&key) {
                return *known;
            }
            let same = index.files().get(file).is_some_and(|facts| {
                let source: &str = &facts.data().source;
                reconstruct_old_source(source, changed).is_some_and(|before| {
                    let after = name_sources(source, stack, &names);
                    after.is_some() && name_sources(&before, stack, &names) == after
                })
            });
            syntax
                .path_memo
                .borrow_mut()
                .unedited_modules
                .insert(key, same);
            same
        })
    }

    /// The route's modules with every module around them, up to the crate
    /// root, and the names looked up in them: the owner's, and those of the
    /// modules. No module on the way is renamed, so the names are the same
    /// wherever they are looked up.
    fn lookups(&self, index: &RustIndex, syntax: &OwnerPinSyntax) -> Option<FollowedRoute> {
        let route = self.route.borrow();
        let mut names = route.names.clone();
        names.insert(strip_raw(self.name).to_string());
        let mut modules = route.modules.clone();
        let nesting =
            syntax.item_nesting(index, self.owner_file, self.name, self.owner_start_line)?;
        modules.insert((self.owner_file.clone(), nesting.modules));
        let files: BTreeSet<PathBuf> = modules.iter().map(|(file, _)| file.clone()).collect();
        for file in &files {
            for edge in index.execution_context(file)?.edges {
                let (_, declared) = edge.declaration.split_once("mod ")?;
                names.insert(strip_raw(declared.trim().trim_end_matches(';').trim()).to_string());
                let source = &index.files().get(&edge.parent)?.data().source;
                let scopes = syntax.file_scopes(index, &edge.parent)?;
                let stack = scopes.scope_at(source, edge.line)?.stack.clone();
                modules.insert((edge.parent, stack));
            }
        }
        for (file, stack) in modules.clone() {
            names.extend(stack.iter().cloned());
            for depth in 0..stack.len() {
                modules.insert((file.clone(), stack[..depth].to_vec()));
            }
        }
        Some(FollowedRoute { modules, names })
    }
}

/// What in the module `stack` of `source` can give one of `names`: the
/// imports, modules and other items of the name, every glob import and
/// `extern crate`, and, beside a glob, what may write an item unseen. None
/// when the module is not there once.
fn name_sources(source: &str, stack: &[String], names: &BTreeSet<String>) -> Option<Vec<String>> {
    let parse = parse_clean_source_file_memoized(source)?;
    let items = direct_items(&parse.tree(), stack)?;
    let mut found: Vec<String> = Vec::new();
    let mut globs = false;
    for item in &items {
        let header = |what: String| {
            let visibility = ast::AnyHasVisibility::cast(item.syntax().clone())
                .and_then(|item| item.visibility())
                .map(|visibility| spelled(visibility.syntax()))
                .unwrap_or_default();
            let attributes: Vec<String> = item
                .attrs()
                .filter(|attribute| !attribute_is_inert_builtin(attribute))
                .map(|attribute| spelled(attribute.syntax()))
                .collect();
            format!("{attributes:?} {visibility} {what}")
        };
        match item {
            ast::Item::Use(import) => {
                for path in flattened_use_paths(&import.syntax().text().to_string()) {
                    let glob = path.path.ends_with('*');
                    let named = path.path.strip_suffix("::self").unwrap_or(&path.path);
                    let bound = path
                        .alias
                        .as_deref()
                        .or_else(|| named.rsplit("::").next())
                        .map(strip_raw);
                    if glob || bound.is_none_or(|bound| names.contains(bound)) {
                        globs |= glob;
                        found.push(header(format!("use {named} as {bound:?}")));
                    }
                }
            }
            ast::Item::ExternCrate(krate) => found.push(header(spelled(krate.syntax()))),
            ast::Item::ExternBlock(block) => found.push(header(spelled(block.syntax()))),
            _ => {
                let Some(name) = ast::AnyHasName::cast(item.syntax().clone())
                    .and_then(|item| ast::HasName::name(&item))
                else {
                    continue;
                };
                let name = strip_raw(name.text()).to_string();
                if names.contains(&name) {
                    let in_file = matches!(item, ast::Item::Module(module)
                        if module.item_list().is_none());
                    found.push(header(format!(
                        "{:?} {name} {in_file}",
                        item.syntax().kind()
                    )));
                }
            }
        }
    }
    if globs {
        for item in &items {
            if let ast::Item::MacroCall(call) = item {
                found.push(spelled(call.syntax()));
            }
            found.extend(
                item.attrs()
                    .filter(|attribute| {
                        !(attribute_is_inert_builtin(attribute)
                            || builtin_derive_only(attribute)
                            || is_other_builtin_attribute(attribute))
                    })
                    .map(|attribute| spelled(attribute.syntax())),
            );
        }
    }
    // `#![cfg(..)]` on the module itself.
    let around = match items.first().and_then(|item| item.syntax().parent()) {
        Some(module) => module,
        None => return Some(found),
    };
    found.extend(
        around
            .children()
            .filter_map(ast::Attr::cast)
            .filter(|attribute| !attribute_is_inert_builtin(attribute))
            .map(|attribute| spelled(attribute.syntax())),
    );
    found.sort();
    Some(found)
}

/// The tokens of `node` apart from comments and whitespace.
fn spelled(node: &SyntaxNode) -> String {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect::<Vec<_>>()
        .join(" ")
}
