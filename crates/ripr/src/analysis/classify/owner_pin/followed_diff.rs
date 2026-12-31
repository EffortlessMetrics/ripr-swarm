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
use super::{FreeOwnerBinding, OwnerPinSyntax, composed_root, strip_raw, whole_word_offsets};
use crate::analysis::classify::call_identity::{integration_test_root, under_tests_dir};
use crate::analysis::classify::related_tests::normalize_path;
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::cfg_predicates::attribute_requires_test;
use crate::analysis::facts::inert_attribute::{attribute_is_inert_builtin, builtin_derive_only};
use crate::analysis::rust_index::{RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasAttrs, HasName},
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
    /// #22022: even adding a dotted or escaped key for an inherited
    /// edition can change where a leading `::` starts.
    pub(super) manifest_edits_beyond_version: bool,
    /// Dependencies a manifest edit adds. One may stand in a `[patch]` table
    /// and give a crate of its name to another folder.
    added_dependencies: Arc<BTreeSet<String>>,
    by_path: Arc<BTreeMap<String, ChangedFile>>,
    /// Files the diff moves here from somewhere that is not the same module's
    /// other file name. What stood at their module path before is not known.
    moved_in: Arc<BTreeSet<String>>,
    /// Files the diff moves to the same module's other file name.
    respelled: Arc<BTreeSet<String>>,
}

impl EditedFiles {
    /// For a scan without a diff: every file is as it was.
    pub(in crate::analysis) fn none() -> Self {
        Self::from_changed_files([], true, &[])
    }

    pub(in crate::analysis) fn from_changed_files<'a>(
        files: impl IntoIterator<Item = &'a ChangedFile>,
        complete: bool,
        renames: &[(PathBuf, PathBuf)],
    ) -> Self {
        let mut manifest_moves_names = false;
        let mut manifest_edits_beyond_version = renames
            .iter()
            .any(|(old, new)| old.ends_with("Cargo.toml") || new.ends_with("Cargo.toml"));
        let mut added_dependencies = BTreeSet::new();
        let mut by_path = BTreeMap::new();
        for file in files {
            if file.path.ends_with("Cargo.toml") {
                manifest_moves_names |= manifest_edit_moves_names(file);
                manifest_edits_beyond_version |= !replaces_only_version(file);
                added_dependencies.extend(
                    file.added_lines
                        .iter()
                        .filter(|line| sets_key(&line.text, "path"))
                        .filter_map(|line| first_key(&line.text))
                        .map(|key| key.replace('-', "_")),
                );
            } else if file
                .path
                .extension()
                .is_some_and(|extension| extension == "rs")
            {
                by_path.insert(normalize_path(&file.path), file.clone());
            }
        }
        let (respelled, moved_in): (Vec<_>, Vec<_>) = renames
            .iter()
            .partition(|(old, new)| module_path(old) == module_path(new));
        let new_paths = |moves: Vec<&(PathBuf, PathBuf)>| {
            Arc::new(moves.iter().map(|(_, new)| normalize_path(new)).collect())
        };
        Self {
            complete,
            manifest_moves_names,
            manifest_edits_beyond_version,
            added_dependencies: Arc::new(added_dependencies),
            by_path: Arc::new(by_path),
            moved_in: new_paths(moved_in),
            respelled: new_paths(respelled),
        }
    }
}

/// `rates.rs` and `rates/mod.rs` are two names for the file of one module.
fn module_path(file: &Path) -> PathBuf {
    if file.file_name().is_some_and(|name| name == "mod.rs") {
        file.parent().unwrap_or(file).to_path_buf()
    } else {
        file.with_extension("")
    }
}

/// A one-line version bump keeps the edition, crate name and library
/// root. Other manifest edits need facts about the old manifest that
/// the additional absolute-import reading does not have.
fn replaces_only_version(file: &ChangedFile) -> bool {
    let ([old], [new]) = (file.removed_lines.as_slice(), file.added_lines.as_slice()) else {
        return false;
    };
    old.line == new.line
        && [old, new].iter().all(|line| {
            line.text.parse::<toml::Table>().is_ok_and(|table| {
                table.len() == 1 && table.get("version").is_some_and(toml::Value::is_str)
            })
        })
}

/// Whether the edit sets or drops a key that names a crate or its root, or
/// changes a table's header over keys that stay. A manifest the diff adds
/// moves no name that was there before, and neither does a dependency it adds
/// on one line, `h = { path = "h" }`.
fn manifest_edit_moves_names(file: &ChangedFile) -> bool {
    // A line put above an old manifest is line 1 too, but a second
    // `[package]` is no manifest.
    let added = file.removed_lines.is_empty()
        && file.added_lines.iter().any(|line| line.line == 1)
        && file
            .added_lines
            .iter()
            .any(|line| line.text.trim() == "[package]");
    let header = |text: &str| text.trim_start().starts_with('[');
    let names = |text: &str| {
        ["path", "package", "name", "edition"]
            .iter()
            .any(|key| sets_key(text, key))
    };
    let new_dependency = |text: &str| {
        text.split_once('{').is_some_and(|(key, _)| !names(key))
            && !sets_key(text, "package")
            && first_key(text)
                .is_some_and(|key| !["lib", "patch", "replace"].contains(&key.as_str()))
            && file
                .removed_lines
                .iter()
                .all(|line| first_key(&line.text) != first_key(text))
    };
    !added
        && (file.removed_lines.iter().any(|line| header(&line.text))
            || file.removed_lines.iter().any(|line| names(&line.text))
            || file.added_lines.iter().any(|line| {
                line.text.trim_start().starts_with("[lib")
                    || (names(&line.text) && !new_dependency(&line.text))
            }))
}

/// The key a manifest line starts with, up to its first dot.
fn first_key(line: &str) -> Option<String> {
    let (key, _) = line.split_once(['=', '.'])?;
    Some(key.trim().trim_matches(['"', '\'']).to_string())
}

/// Whether `line` holds `key =`, bare, quoted or as the end of a dotted key.
fn sets_key(line: &str, key: &str) -> bool {
    line.match_indices(key).any(|(at, _)| {
        !line[..at].ends_with(|ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '-'))
            && line[at + key.len()..]
                .trim_start_matches(['"', '\''])
                .trim_start()
                .starts_with('=')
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

    /// Adds what `inner`, a copy of this binding, looked up on its way.
    pub(super) fn add_route_of(&self, inner: FreeOwnerBinding<'_>) {
        let inner = inner.route.into_inner();
        let mut route = self.route.borrow_mut();
        route.modules.extend(inner.modules);
        route.names.extend(inner.names);
    }

    /// Whether the diff left every name on the route this binding followed
    /// for `test` as it was. A caller that does not say what the diff edits
    /// gets no; a scan without a diff says that nothing is edited.
    pub(super) fn route_is_unedited(
        &self,
        test: &TestSummary,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let Some(edited) = &syntax.edited_files else {
            return false;
        };
        if !edited.complete || edited.manifest_moves_names {
            return false;
        }
        let Some(FollowedRoute { modules, names }) = self.lookups(test, index, syntax) else {
            return false;
        };
        if !names.is_disjoint(&edited.added_dependencies) {
            return false;
        }
        let test_root = composed_root(&test.file, index);
        modules.iter().all(|(file, stack)| {
            // A module of an integration test. A module of a binary or of the
            // library is not: its unit tests stand beside what they test.
            if under_tests_dir(&test.file)
                && under_tests_dir(file)
                && composed_root(file, index) == test_root
            {
                return true;
            }
            let path = normalize_path(file);
            if edited.moved_in.contains(&path) {
                return false;
            }
            // `#[path = "y.rs"]` in `m.rs` and in `m/mod.rs` are two files.
            if edited.respelled.contains(&path)
                && index.files().get(file).is_none_or(|facts| {
                    let masked = mask_comments_and_strings(&facts.data().source);
                    !whole_word_offsets(&masked, "path").is_empty()
                })
            {
                return false;
            }
            let Some(changed) = edited.by_path.get(&path) else {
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
    fn lookups(
        &self,
        test: &TestSummary,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> Option<FollowedRoute> {
        let route = self.route.borrow();
        let mut names = route.names.clone();
        names.insert(strip_raw(self.name).to_string());
        let mut modules = route.modules.clone();
        let nesting = syntax.item_nesting(
            index,
            self.owner_file,
            self.name,
            self.owner_start_line,
            Some(&test.file),
            false,
        )?;
        modules.insert((self.owner_file.clone(), nesting.modules));
        // A `#[test]` in a module that product code shares.
        if !integration_test_root(index, &test.file) {
            let source: &str = &index.files().get(&test.file)?.data().source;
            let scopes = syntax.file_scopes(index, &test.file)?;
            let stack = scopes.scope_of_test(source, test)?.stack.clone();
            let context = index.execution_context(&test.file)?;
            if !context.edges.iter().any(|edge| edge.requires_test)
                && !stands_in_test_module(source, &stack)
            {
                modules.insert((test.file.clone(), stack));
            }
        }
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

/// Whether a module around the items of `stack` is built only for tests.
fn stands_in_test_module(source: &str, stack: &[String]) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return false;
    };
    let tree = parse.tree();
    (0..stack.len()).any(|depth| {
        direct_items(&tree, &stack[..depth])
            .into_iter()
            .flatten()
            .any(|item| {
                let ast::Item::Module(module) = item else {
                    return false;
                };
                module
                    .name()
                    .is_some_and(|name| strip_raw(name.text()) == stack[depth])
                    && module.attrs().any(|attribute| {
                        attribute_requires_test(&attribute.syntax().text().to_string())
                    })
            })
    })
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
    // A name that was private is one the old crate did not hand out, and then the
    // test did not build, so visibility is left out.
    for item in &items {
        let header = |what: String| {
            let attributes: Vec<String> = item
                .attrs()
                .filter(|attribute| !attribute_is_inert_builtin(attribute))
                .map(|attribute| spelled(attribute.syntax()))
                .collect();
            format!("{attributes:?} {what}")
        };
        match item {
            ast::Item::Use(import) => {
                for leaf in import
                    .syntax()
                    .descendants()
                    .filter_map(ast::UseTree::cast)
                    .filter(|tree| tree.use_tree_list().is_none())
                {
                    let path = leaf_path(&leaf);
                    let glob = leaf.star_token().is_some();
                    let bound = match leaf.rename() {
                        Some(rename) => rename.name().map(|name| name.text().to_string()),
                        None => path.iter().rfind(|part| *part != "self").cloned(),
                    };
                    let named = bound
                        .as_deref()
                        .is_none_or(|bound| names.contains(strip_raw(bound)));
                    if glob || named {
                        globs |= glob;
                        found.push(header(format!("use {path:?} {glob} as {bound:?}")));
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

/// The whole path of one imported name, each brace group's prefix included.
/// A leading `::` is an empty first part.
fn leaf_path(leaf: &ast::UseTree) -> Vec<String> {
    let mut groups: Vec<ast::Path> = leaf
        .syntax()
        .ancestors()
        .filter_map(ast::UseTree::cast)
        .filter_map(|tree| tree.path())
        .collect();
    groups.reverse();
    groups
        .iter()
        .flat_map(|path| {
            let text = spelled(path.syntax());
            let parts: Vec<String> = text
                .split("::")
                .map(|part| strip_raw(part.trim()).to_string())
                .collect();
            parts
        })
        .collect()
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
