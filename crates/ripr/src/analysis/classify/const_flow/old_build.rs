//! #21255: whether the names a test uses led to the changed constant's reader
//! before the diff too. With `pub use self::tw::scale;` rewritten to
//! `pub use self::rates::scale;` beside the constant, an unedited reader
//! answers a test that another function answered before, and the test may have
//! passed.
//!
//! The answer is the ordinary name lookup, asked of the old files with the new
//! tests in them. That index is built only for a diff that touches an import,
//! a module or an item a test of the constant may go through.

use super::admission::{is_inert, test_calls_the_readers, tokens};
use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::classify::call_identity::under_tests_dir;
use crate::analysis::classify::related_tests::normalize_path;
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::facts::cfg_predicates::attributes_require_test;
use crate::analysis::facts::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::rust_index::{build_analysis_index_from_loaded_files, is_test_file};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasModuleItem, HasName},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// The diff's files, and what they held before it, read once per run.
#[derive(Clone, Debug, Default)]
pub(super) struct OldBuild {
    root: PathBuf,
    files: Arc<Vec<ChangedFile>>,
    /// The names the diff gives otherwise than before. `None` when an old file
    /// cannot be rebuilt.
    changed: Arc<OnceLock<Option<BTreeSet<String>>>>,
    index: Arc<OnceLock<Option<(RustIndex, OwnerPinSyntax)>>>,
}

impl OldBuild {
    pub(super) fn new(root: &Path, files: Vec<ChangedFile>) -> Self {
        Self {
            root: root.to_path_buf(),
            files: Arc::new(files),
            ..Self::default()
        }
    }

    /// Whether each call of `test` that reaches one of `readers` reached it in
    /// the old files too.
    pub(super) fn leads_to(
        &self,
        test: &TestSummary,
        readers: &[&FunctionSummary],
        index: &RustIndex,
    ) -> bool {
        let Some(changed) = self
            .changed
            .get_or_init(|| changed_names(&self.files, index))
        else {
            return false;
        };
        if changed.is_empty() {
            return true;
        }
        let Some(mut names) = index
            .files()
            .get(&test.file)
            .and_then(|facts| qualifiers(&facts.source))
        else {
            return false;
        };
        names.insert(ANY.to_string());
        for reader in readers {
            names.insert(plain(&reader.name));
            names.extend(module_path(&reader.file));
        }
        if names.is_disjoint(changed) {
            return true;
        }
        let Some((old, syntax)) = self
            .index
            .get_or_init(|| old_index(&self.root, &self.files, index))
        else {
            return false;
        };
        let tests = old.tests();
        let mut tests = tests
            .iter()
            .filter(|old| old.file == test.file && old.name == test.name && old.body == test.body);
        let (Some(test), None) = (tests.next(), tests.next()) else {
            return false;
        };
        let functions = old.functions();
        let mut before = Vec::new();
        for reader in readers {
            let mut named = functions
                .iter()
                .filter(|old| old.file == reader.file && old.name == reader.name);
            let (Some(reader), None) = (named.next(), named.next()) else {
                return false;
            };
            before.push(reader);
        }
        test_calls_the_readers(test, &before, old, syntax)
    }
}

/// Stands for every name: a glob import or a macro call may give any.
const ANY: &str = "*";

fn plain(name: impl AsRef<str>) -> String {
    name.as_ref().trim_start_matches("r#").to_string()
}

/// The modules a file path spells below its source root, the crate's own root
/// file as none.
fn module_path(file: &Path) -> Vec<String> {
    let path = normalize_path(file);
    let path = path.trim_end_matches(".rs");
    let below = path.rsplit_once("src/").map_or(path, |(_, below)| below);
    let mut modules: Vec<String> = below.split('/').map(plain).collect();
    if matches!(
        modules.last().map(String::as_str),
        Some("lib" | "main" | "mod")
    ) {
        modules.pop();
    }
    modules
}

/// What stands before a `::` in the paths of `source`.
fn qualifiers(source: &str) -> Option<BTreeSet<String>> {
    let parse = parse_clean_source_file_memoized(source)?;
    let root = parse.tree();
    Some(
        root.syntax()
            .descendants()
            .filter_map(ast::Path::cast)
            .filter(|path| {
                path.syntax().parent().is_some_and(|around| {
                    ast::Path::can_cast(around.kind())
                        || ast::UseTree::cast(around).is_some_and(|tree| {
                            tree.use_tree_list().is_some() || tree.star_token().is_some()
                        })
                })
            })
            .filter_map(|path| Some(plain(path.segment()?.name_ref()?.text())))
            .collect(),
    )
}

/// Whether `file` is an integration test, or holds unit tests and nothing else
/// by its name.
fn is_test_only(file: &Path, has_tests: bool) -> bool {
    let stem = file.file_stem().and_then(|stem| stem.to_str());
    under_tests_dir(file)
        || has_tests
            && (is_test_file(file)
                || stem.is_some_and(|stem| {
                    matches!(stem, "test" | "tests")
                        || stem.ends_with("_test")
                        || stem.ends_with("_tests")
                }))
}

/// The changed files that are product code, with their old text.
fn old_sources(files: &[ChangedFile], index: &RustIndex) -> Option<BTreeMap<PathBuf, String>> {
    let mut old = BTreeMap::new();
    for file in files {
        // A fixture or a template is no file of the build.
        let Some(facts) = index.files().get(&file.path) else {
            continue;
        };
        if !is_test_only(&file.path, !facts.tests.is_empty()) {
            old.insert(
                file.path.clone(),
                reconstruct_old_source(&facts.source, file)?,
            );
        }
    }
    Some(old)
}

/// The names that a changed file gives by another item than before. A module or
/// an import that is gone stands for every name, since a `use` in any file may
/// have gone through it.
fn changed_names(files: &[ChangedFile], index: &RustIndex) -> Option<BTreeSet<String>> {
    let mut changed = BTreeSet::new();
    for (path, before) in old_sources(files, index)? {
        let source = &index.files().get(&path)?.source;
        // A file that does not parse is in neither build.
        let (Some(old), Some(new)) = (routes(&before), routes(source)) else {
            continue;
        };
        for route in old.symmetric_difference(&new) {
            // No test calls a type through a `use` of the type.
            // Nor does one of the standard library lead to a reader.
            let led_on = route.item.starts_with("mod")
                || route.item.starts_with("use")
                    && !["use std::", "use core::", "use alloc::"]
                        .iter()
                        .any(|standard| route.item.starts_with(standard))
                    && route.name.starts_with(|ch: char| !ch.is_uppercase());
            let moved = led_on && old.contains(route);
            changed.insert(if moved {
                ANY.to_string()
            } else {
                route.name.clone()
            });
        }
    }
    Some(changed)
}

/// The project before the diff, with the tests it has after it.
fn old_index(
    root: &Path,
    files: &[ChangedFile],
    index: &RustIndex,
) -> Option<(RustIndex, OwnerPinSyntax)> {
    let old = old_sources(files, index)?;
    let mut sources = Vec::new();
    for (path, facts) in index.files().iter() {
        let source = match old.get(path) {
            // The diff adds the file.
            Some(before) if before.trim().is_empty() => continue,
            Some(before) => with_tests_of(before, &facts.source)?,
            None => facts.source.to_string(),
        };
        sources.push((path.clone(), source.into_bytes()));
    }
    let old = build_analysis_index_from_loaded_files(root, &sources, &[]).ok()?;
    Some((old.index, OwnerPinSyntax::default()))
}

/// `before` with its test-only items replaced by those of `after`.
fn with_tests_of(before: &str, after: &str) -> Option<String> {
    let test_items = |source: &str| -> Option<Vec<SyntaxNode>> {
        let parse = parse_clean_source_file_memoized(source)?;
        Some(
            parse
                .tree()
                .items()
                .map(|item| item.syntax().clone())
                .filter(|item| {
                    attributes_require_test(
                        item.children()
                            .filter_map(ast::Attr::cast)
                            .map(|attribute| attribute.syntax().text().to_string()),
                    )
                })
                .collect(),
        )
    };
    let mut text = String::new();
    let mut at = 0;
    for item in test_items(before)? {
        let range = item.text_range();
        text.push_str(before.get(at..usize::from(range.start()))?);
        at = usize::from(range.end());
    }
    text.push_str(before.get(at..)?);
    for item in test_items(after)? {
        text.push('\n');
        text.push_str(&item.text().to_string());
        text.push('\n');
    }
    Some(text)
}

/// One way a module gives a name: a declaration or one leaf of a `use`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Route {
    name: String,
    /// The keyword of the item and the path of a `use`, or the text of a
    /// macro call.
    item: String,
    /// The modules around it, and the attributes on the way.
    place: Vec<String>,
}

/// The names each module of `source` gives outside test-only items.
fn routes(source: &str) -> Option<BTreeSet<Route>> {
    let parse = parse_clean_source_file_memoized(source)?;
    let root = parse.tree();
    let mut found = BTreeSet::new();
    for item in root.syntax().descendants().filter_map(ast::Item::cast) {
        let node = item.syntax();
        // An item of a body, or a macro in an expression, names nothing outside.
        if !node.parent().is_some_and(|around| {
            ast::ItemList::can_cast(around.kind()) || ast::SourceFile::can_cast(around.kind())
        }) {
            continue;
        }
        let attributes: Vec<ast::Attr> = node
            .ancestors()
            .flat_map(|around| {
                around
                    .children()
                    .filter_map(ast::Attr::cast)
                    .collect::<Vec<_>>()
            })
            .collect();
        let text = |attribute: &ast::Attr| attribute.syntax().text().to_string();
        if attributes_require_test(attributes.iter().map(text)) {
            continue;
        }
        let place: Vec<String> = super::admission::enclosing(node)
            .into_iter()
            .chain(
                attributes
                    .iter()
                    .filter(|attribute| !is_inert(attribute) && !is_header(attribute))
                    .map(text),
            )
            .collect();
        let mut give = |name: String, item: String| {
            found.insert(Route {
                name,
                item,
                place: place.clone(),
            });
        };
        let mut declare = |name: Option<ast::Name>, item: &str| {
            if let Some(name) = name {
                give(plain(name.text()), item.to_string());
            }
        };
        match &item {
            // A body that moves to a file may give other names there.
            ast::Item::Module(module) => {
                let item = module.item_list().map_or("mod", |_| "mod {}");
                declare(module.name(), item);
            }
            ast::Item::Fn(function) => declare(function.name(), "fn"),
            ast::Item::Const(constant) => declare(constant.name(), "const"),
            ast::Item::Static(value) => declare(value.name(), "static"),
            ast::Item::Use(import) => {
                for leaf in leaves(&import.use_tree()?, "")? {
                    give(leaf.name, format!("use {}", leaf.path));
                }
            }
            // `thread_local!` and `lazy_static!` declare no function.
            ast::Item::MacroCall(call) => {
                let called = call.path().and_then(|path| path.segment());
                let called = called.and_then(|name| Some(plain(name.name_ref()?.text())));
                if !matches!(called.as_deref(), Some("thread_local" | "lazy_static")) {
                    give(ANY.to_string(), tokens(call.syntax()).join(" "));
                }
            }
            _ => {}
        }
    }
    Some(found)
}

/// An attribute of the whole file that leaves the file in every build.
fn is_header(attribute: &ast::Attr) -> bool {
    attribute
        .syntax()
        .parent()
        .is_some_and(|file| ast::SourceFile::can_cast(file.kind()))
        && match attribute.meta() {
            Some(ast::Meta::CfgMeta(_)) => false,
            Some(ast::Meta::CfgAttrMeta(adds)) => !adds
                .metas()
                .any(|meta| matches!(meta, ast::Meta::CfgMeta(_))),
            _ => true,
        }
}

struct Leaf {
    name: String,
    path: String,
}

/// The names one `use` tree brings, under `prefix`. A glob of the standard
/// library brings no function of the workspace.
fn leaves(tree: &ast::UseTree, prefix: &str) -> Option<Vec<Leaf>> {
    let own = tree.path().map(|path| {
        path.syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect::<String>()
    });
    let path = [Some(prefix.to_string()), own]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("::");
    if let Some(list) = tree.use_tree_list() {
        let mut found = Vec::new();
        for tree in list.use_trees() {
            found.extend(leaves(&tree, &path)?);
        }
        return Some(found);
    }
    if tree.star_token().is_some() {
        let root = path.trim_start_matches("::").split("::").next()?;
        if matches!(root, "std" | "core" | "alloc") {
            return Some(Vec::new());
        }
        return Some(vec![Leaf {
            name: ANY.to_string(),
            path,
        }]);
    }
    let path = path.trim_end_matches("::self").to_string();
    let name = match tree.rename() {
        Some(rename) => match rename.name() {
            Some(name) => plain(name.text()),
            None => return Some(Vec::new()),
        },
        None => plain(path.rsplit("::").next()?),
    };
    Some(vec![Leaf { name, path }])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(source: &str) -> Option<BTreeSet<Route>> {
        routes(source)
    }

    #[test]
    fn a_use_tree_gives_each_leaf_and_no_test_only_name() {
        let source = "pub use a::{b, c as d, e::{self, *}, _x as _};\nuse std::fmt::*;\n#[cfg(test)]\nmod tests { use super::*; }\n";
        let names: Vec<String> = given(source)
            .into_iter()
            .flatten()
            .map(|route| route.name)
            .collect();
        assert_eq!(names, ["*", "b", "d", "e"]);
    }

    #[test]
    fn a_body_or_visibility_edit_changes_no_route() {
        assert_eq!(
            given("mod m;\nfn f() { 1 }\nuse a::{b, c};\n"),
            given("#[doc(hidden)]\npub mod m;\nfn f() { use x::y; 2 }\nuse a::c;\nuse a::b;\n")
        );
        assert_ne!(given("mod m;\n"), given("#[path = \"n.rs\"]\nmod m;\n"));
    }

    #[test]
    fn the_old_file_gets_the_new_tests() {
        let old = "use a::f;\n#[cfg(test)]\nmod tests { fn old() {} }\nfn g() {}\n";
        let new = "use b::f;\nfn g() {}\n#[cfg(test)]\nmod tests { fn new() {} }\n";
        assert_eq!(
            with_tests_of(old, new).as_deref(),
            Some("use a::f;\n\nfn g() {}\n\n#[cfg(test)]\nmod tests { fn new() {} }\n")
        );
    }
}
