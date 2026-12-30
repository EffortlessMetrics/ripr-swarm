//! #21255: whether the names a test uses led to the changed constant's reader
//! before the diff too. With `pub use self::tw::scale;` rewritten to
//! `pub use self::rates::scale;` beside the constant, an unedited reader
//! answers a test that another function answered before, and the test may have
//! passed.
//!
//! The answer is the ordinary name lookup, asked of the old files with the new
//! tests in them. That index is built only for a diff that touches an import,
//! a module or an item a test of the constant may go through. The kinds of item
//! `routes` passes over (`extern crate`, `macro_rules!`, types) need no look: the
//! lookup follows none of them to a reader today.

use super::admission::{
    enclosing, is_inert, reader_call_prefixes_in_test, test_calls_the_readers, tokens,
};
use crate::analysis::classify::call_identity::{integration_test_root, prime_call_identity_shapes};
use crate::analysis::classify::owner_pin::targeted_free_call_reaches_owner;
use crate::analysis::classify::related_tests::normalize_path;
use crate::analysis::classify::{EditedFiles, OwnerPinSyntax};
use crate::analysis::committed_source;
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::facts::cfg_predicates::attributes_require_test;
use crate::analysis::facts::{FunctionContainer, FunctionSummary, RustIndex, TestSummary};
use crate::analysis::rust_index::build_analysis_index_from_loaded_files;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::analysis::syntax::ra::has_test_attribute;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasAttrs, HasName},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// The diff's files, `None` when they are not all known, and the project they
/// belong to as it was before them.
#[derive(Clone, Debug, Default)]
pub(super) struct OldBuild {
    root: PathBuf,
    files: Arc<Option<Vec<ChangedFile>>>,
    deleted_paths: Arc<Vec<PathBuf>>,
    primed: Arc<OnceLock<Primed>>,
}

#[derive(Debug)]
struct Primed {
    changed: Changed,
    /// Built when a test of a changed constant may go through one of them.
    index: Option<(RustIndex, OwnerPinSyntax)>,
}

/// What the diff gives otherwise than before, outside the tests.
#[derive(Debug, Default)]
struct Changed {
    /// The names, or [`ANY`].
    names: BTreeSet<String>,
    /// Each changed `use`: its file, the modules around it, and its name.
    imports: BTreeSet<(PathBuf, Vec<String>, String)>,
    /// A `Cargo.toml` `[lib] path` edit the old-files map cannot replay.
    cargo_root_moved: bool,
    /// `changed_names` could not list what moved (macros, opaque layout).
    layout_unreadable: bool,
    /// A `src/**/*.rs` file was deleted without a same-path replay in the diff map.
    deleted_src_module: bool,
}

impl OldBuild {
    pub(super) fn with_deleted_paths(
        root: &Path,
        files: Option<Vec<ChangedFile>>,
        deleted_paths: Vec<PathBuf>,
    ) -> Self {
        Self {
            root: root.to_path_buf(),
            files: Arc::new(files),
            deleted_paths: Arc::new(deleted_paths),
            primed: Arc::default(),
        }
    }

    pub(in crate::analysis) fn redirect_active(&self) -> bool {
        self.primed.get().is_some_and(|primed| {
            let changed = &primed.changed;
            !changed.layout_unreadable
                && (!changed.imports.is_empty()
                    || changed.cargo_root_moved
                    || changed.deleted_src_module
                    || !changed.names.is_empty())
        })
    }

    /// Whether a diff may have rerouted imports though no constant value changed.
    pub(super) fn should_prime_layout_redirect(&self, index: &RustIndex) -> bool {
        if self.deleted_paths.iter().any(|path| {
            path.extension().is_some_and(|extension| extension == "rs")
                && path.components().any(|part| part.as_os_str() == "src")
        }) {
            return true;
        }
        let Some(files) = self.files.as_deref() else {
            return false;
        };
        old_sources(files, index)
            .is_some_and(|sources| sources.values().any(|before| !before.trim().is_empty()))
    }

    /// Read the old files, and index the old project when a function that
    /// mentions one of `constants` may have been reached otherwise. Building an
    /// index is parallel work, so it cannot wait for the first probe that asks:
    /// its worker could steal a sibling that waits for the same answer.
    pub(super) fn prime(&self, constants: &[String], index: &RustIndex) {
        self.primed.get_or_init(|| {
            let known = self.files.as_deref();
            let Some((files, changed)) = known.and_then(|files| {
                Some((
                    files,
                    changed_names(files, self.deleted_paths.as_ref(), &self.root, index)?,
                ))
            }) else {
                return Primed {
                    changed: Changed {
                        names: [ANY.to_string()].into(),
                        layout_unreadable: true,
                        ..Changed::default()
                    },
                    index: None,
                };
            };
            let wanted = changed.names.contains(ANY)
                || constants.is_empty() && changed.deleted_src_module
                || !changed.names.is_empty()
                    && !changed.names.is_disjoint(&names_around(constants, index));
            let index = wanted
                .then(|| {
                    if changed.cargo_root_moved {
                        None
                    } else {
                        old_index(&self.root, files, index)
                    }
                })
                .flatten();
            Primed { changed, index }
        });
    }

    /// Whether reach credit for `readers` should be withheld because the old
    /// project routed the test through another implementation (#22119).
    pub(super) fn withhold_redirect_reach(
        &self,
        test: &TestSummary,
        readers: &[&FunctionSummary],
        index: &RustIndex,
    ) -> bool {
        let Some(Primed {
            changed,
            index: old,
        }) = self.primed.get()
        else {
            return false;
        };
        if changed.names.is_empty() && !changed.deleted_src_module {
            return false;
        }
        let Some(mut names) = names_in(test, index) else {
            return false;
        };
        names.insert(ANY.to_string());
        for reader in readers {
            names.extend(names_to(reader));
        }
        if names.is_disjoint(&changed.names) && !changed.deleted_src_module {
            return false;
        }
        if changed.imports_beside(test, &names, index) {
            return true;
        }
        let Some((old, syntax)) = old else {
            return changed.cargo_root_moved
                && readers.iter().any(|reader| {
                    matches!(reader.item.container, FunctionContainer::Free)
                        && bare_reader_calls_in_test(test, &reader.name)
                });
        };
        let tests = old.tests();
        let test = if index.doctest_source(test).is_some() {
            test
        } else {
            let mut same = tests.iter().filter(|old| {
                old.file == test.file && old.name == test.name && old.body == test.body
            });
            let (Some(test), None) = (same.next(), same.next()) else {
                return false;
            };
            test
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
        for reader in &before {
            if !matches!(reader.item.container, FunctionContainer::Free) {
                continue;
            }
            let Some(prefixes) = reader_call_prefixes_in_test(test, &reader.name) else {
                return false;
            };
            let bare: Vec<_> = prefixes.iter().filter(|prefix| prefix.is_none()).collect();
            if bare.is_empty() {
                continue;
            }
            if bare.iter().all(|prefix| {
                targeted_free_call_reaches_owner(test, reader, prefix.as_deref(), old, syntax)
            }) {
                continue;
            }
            if bare_call_proved_other_named_target(test, reader, old, syntax) {
                return true;
            }
        }
        false
    }

    /// #22119: whether reach credit for an changed **owner** should be dropped
    /// because the diff redirected how the test reaches it.
    pub(super) fn import_redirect_withholds_reach(
        &self,
        test: &TestSummary,
        readers: &[&FunctionSummary],
        index: &RustIndex,
    ) -> bool {
        self.withhold_redirect_reach(test, readers, index)
    }

    /// Whether each call of `test` that reaches one of `readers` reached it in
    /// the old project too (#21255 constant readers; unchanged on `main`).
    pub(super) fn leads_to(
        &self,
        test: &TestSummary,
        readers: &[&FunctionSummary],
        index: &RustIndex,
    ) -> bool {
        let Some(Primed {
            changed,
            index: old,
        }) = self.primed.get()
        else {
            return false;
        };
        if changed.names.is_empty() {
            return true;
        }
        let Some(mut names) = names_in(test, index) else {
            return false;
        };
        names.insert(ANY.to_string());
        for reader in readers {
            names.extend(names_to(reader));
        }
        if names.is_disjoint(&changed.names) {
            return true;
        }
        if changed.imports_beside(test, &names, index) {
            return false;
        }
        let Some((old, syntax)) = old else {
            return false;
        };
        let tests = old.tests();
        let test = if index.doctest_source(test).is_some() {
            test
        } else {
            let mut same = tests.iter().filter(|old| {
                old.file == test.file && old.name == test.name && old.body == test.body
            });
            let (Some(test), None) = (same.next(), same.next()) else {
                return false;
            };
            test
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

impl Changed {
    /// Whether an import of one of `names`, or a glob, changed in the module of
    /// `test` or in one around it, which `use super::name` goes through. A test
    /// in a test-only module is in the old project with the imports it has now;
    /// any other has the old ones beside it, which is not what it says today.
    fn imports_beside(
        &self,
        test: &TestSummary,
        names: &BTreeSet<String>,
        index: &RustIndex,
    ) -> bool {
        if index.doctest_source(test).is_some()
            || !self.imports.iter().any(|(file, _, _)| *file == test.file)
        {
            return false;
        }
        let Some(source) = index
            .files()
            .get(&test.file)
            .and_then(|facts| parse_clean_source_file_memoized(&facts.source))
        else {
            return true;
        };
        source
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(|function| {
                function
                    .name()
                    .is_some_and(|name| name.text() == test.name.as_str())
                    && function.attrs().next().is_some()
                    && !stands_in_a_test_only_module(function.syntax())
            })
            .any(|function| {
                let around = enclosing(function.syntax());
                self.imports.iter().any(|(file, modules, name)| {
                    *file == test.file && around.ends_with(modules) && names.contains(name)
                })
            })
    }
}

/// The names on the way from any test to a function that mentions one of
/// `constants`.
fn names_around(constants: &[String], index: &RustIndex) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut readers = BTreeSet::new();
    for function in index.functions().iter() {
        if constants.iter().any(|name| function.body.contains(name)) {
            names.extend(names_to(function));
            readers.insert(function.name.clone());
        }
    }
    let mut seen = BTreeSet::new();
    for test in index.tests().iter() {
        if readers.iter().any(|name| test.body.contains(name))
            && (index.doctest_source(test).is_some() || seen.insert(&test.file))
        {
            names.extend(names_in(test, index).unwrap_or_default());
        }
    }
    names
}

/// The names that the paths of the source `test` stands in go through.
fn names_in(test: &TestSummary, index: &RustIndex) -> Option<BTreeSet<String>> {
    match index.doctest_source(test) {
        Some(source) => qualifiers(source),
        None => qualifiers(&index.files().get(&test.file)?.source),
    }
}

/// The name of `function` and of the modules its file stands for.
fn names_to(function: &FunctionSummary) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = module_path(&function.file).into_iter().collect();
    names.insert(plain(&function.name));
    names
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

/// Whether `file` is in no build but that of the tests: an integration test, or
/// a file with a test-only gate, at its `mod`, of its own or of a file that
/// mounts it. A name such as `load_test.rs` says nothing.
fn is_test_only(file: &Path, index: &RustIndex) -> bool {
    let gates_itself = |file: &Path| {
        index
            .files()
            .get(file)
            .and_then(|facts| parse_clean_source_file_memoized(&facts.source))
            .is_some_and(|parse| is_gated(parse.tree().syntax()))
    };
    integration_test_root(index, file)
        || gates_itself(file)
        || index.files().get(file).is_some_and(|facts| {
            let mounts = &facts.role_provenance;
            mounts.earliest_unresolved_reason.is_none()
                && mounts
                    .edges
                    .iter()
                    .any(|edge| edge.requires_test || gates_itself(&edge.parent))
        })
}

/// The changed files that are product code, with their old text.
fn old_sources(files: &[ChangedFile], index: &RustIndex) -> Option<BTreeMap<PathBuf, String>> {
    let mut old = BTreeMap::new();
    for file in files {
        // A fixture or a template is no file of the build.
        let Some(facts) = index.files().get(&file.path) else {
            continue;
        };
        if !is_test_only(&file.path, index) {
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
/// have gone through it. So does one that is new beside a glob import, which may
/// have given its name before.
fn changed_names(
    files: &[ChangedFile],
    deleted_paths: &[PathBuf],
    root: &Path,
    index: &RustIndex,
) -> Option<Changed> {
    let mut changed = Changed::default();
    let sources = old_sources(files, index)?;
    let mut own_modules = BTreeMap::new();
    for file in files {
        if !file
            .path
            .file_name()
            .is_some_and(|name| name == "Cargo.toml")
        {
            continue;
        }
        let after_owned = manifest_after_text(root, &file.path, index);
        let Some(after) = after_owned.as_deref() else {
            changed.names.insert(ANY.to_string());
            changed.cargo_root_moved = true;
            continue;
        };
        let before = sources
            .get(&file.path)
            .cloned()
            .or_else(|| reconstruct_old_source(after, file));
        let Some(before) = before else {
            continue;
        };
        if cargo_lib_root_moved(&before, after) {
            changed.names.insert(ANY.to_string());
            changed.cargo_root_moved = true;
        }
    }
    // Deleted-module credit is tracked separately from `names` so constant
    // reader flow keeps `main`'s `leads_to` answers (#21255).
    let deleted_src_module = layout_deleted_src_modules(deleted_paths);
    for (path, before) in &sources {
        let source = &index.files().get(path)?.source;
        // The assertion that holds today may have been another one.
        if !std_macros_of(before).is_subset(&std_macros_of(source))
            || before.trim().is_empty() && brought_macros_before(path, &sources, index)
        {
            return None;
        }
        if before.trim().is_empty() {
            // Route diff only for files that existed before (#22119 inserts).
            continue;
        }
        let (Some(old), Some(new)) = (routes(before), routes(source)) else {
            // Outside `src` it is as good as a fixture.
            if path.components().any(|part| part.as_os_str() == "src") {
                return None;
            }
            continue;
        };
        for route in old.symmetric_difference(&new) {
            // No test calls a type through a `use` of the type, and none calls
            // the standard library to reach the workspace.
            if is_standard(&route.item, &mut own_modules, index) {
                continue;
            }
            let led_on = route.item.starts_with("mod")
                || route.item.starts_with("use")
                    && route.name.starts_with(|ch: char| !ch.is_uppercase());
            let beside_glob = || {
                let mut known = old.iter().chain(&new);
                known.any(|other| other.name == ANY && other.modules == route.modules)
            };
            if route.item.starts_with("use") {
                let import = (path.clone(), route.modules.clone(), route.name.clone());
                changed.imports.insert(import);
            }
            let moved = led_on && (old.contains(route) || beside_glob());
            changed.names.insert(if moved {
                ANY.to_string()
            } else {
                route.name.clone()
            });
        }
    }
    Some(Changed {
        deleted_src_module,
        ..changed
    })
}

fn layout_deleted_src_modules(deleted_paths: &[PathBuf]) -> bool {
    deleted_paths.iter().any(|path| {
        path.extension().is_some_and(|extension| extension == "rs")
            && path.components().any(|part| part.as_os_str() == "src")
    })
}

pub(super) fn cargo_lib_root_moved(before: &str, after: &str) -> bool {
    match (
        resolved_lib_target_path(before),
        resolved_lib_target_path(after),
    ) {
        (Some(before_path), Some(after_path)) => before_path != after_path,
        _ => false,
    }
}

/// The `[lib].path` Cargo compiles, defaulting to `src/lib.rs` when omitted.
fn resolved_lib_target_path(manifest: &str) -> Option<String> {
    let value = toml::from_str::<toml::Value>(manifest).ok()?;
    if value.get("workspace").is_some() && value.get("package").is_none() {
        return None;
    }
    if value
        .get("lib")
        .is_some_and(|lib| lib.as_bool() == Some(false))
    {
        return None;
    }
    if value.get("package").is_none() && value.get("lib").is_none() {
        return None;
    }
    let path = value
        .get("lib")
        .and_then(|lib| lib.as_table())
        .and_then(|lib| lib.get("path"))
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .unwrap_or("src/lib.rs");
    Some(path.replace('\\', "/"))
}

/// Whether a bare `reader.name(` call in `test` reaches another definition on
/// `index`, not the `reader` under test (#22119).
fn bare_call_proved_other_named_target(
    test: &TestSummary,
    reader: &FunctionSummary,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    if targeted_free_call_reaches_owner(test, reader, None, index, syntax) {
        return false;
    }
    index.functions().iter().any(|candidate| {
        (candidate.file != reader.file || candidate.start_line != reader.start_line)
            && candidate.name == reader.name
            && targeted_free_call_reaches_owner(test, candidate, None, index, syntax)
    })
}

fn bare_reader_calls_in_test(test: &TestSummary, reader_name: &str) -> bool {
    reader_call_prefixes_in_test(test, reader_name)
        .is_some_and(|prefixes| prefixes.iter().any(Option::is_none))
}

fn manifest_after_text(root: &Path, path: &Path, index: &RustIndex) -> Option<String> {
    if let Some(facts) = index.files().get(path) {
        return Some(facts.source.to_string());
    }
    let bytes = committed_source::read_source_bytes(root, path).ok()??;
    String::from_utf8(bytes).ok()
}

/// Whether the project had a `#[macro_use]` module of the name that the new file
/// `path` stands for. The file it had then is gone, with what it brought.
fn brought_macros_before(
    path: &Path,
    sources: &BTreeMap<PathBuf, String>,
    index: &RustIndex,
) -> bool {
    let Some(name) = module_path(path).pop() else {
        return false;
    };
    let ending = format!(" mod {name}");
    index.files().iter().any(|(file, facts)| {
        let before = sources.get(file).map_or(&*facts.source, String::as_str);
        before.contains("macro_use")
            && std_macros_of(before)
                .iter()
                .any(|item| item.replace("r#", "").ends_with(&ending))
    })
}

/// The macros and imports of `source`, outside its tests, with the name of a
/// standard macro that decides whether an assertion holds. A `#[macro_use]`
/// module or crate may bring one, so it counts by its name and attributes.
fn std_macros_of(source: &str) -> BTreeSet<String> {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return BTreeSet::new();
    };
    let decides = |name: &str| {
        let name = name.trim_start_matches("r#");
        matches!(name, "assert" | "assert_eq" | "assert_ne" | "format")
    };
    let brings = |item: &dyn HasAttrs, name: String| {
        let attributes: Vec<String> = item
            .attrs()
            .filter(|attribute| !is_inert(attribute))
            .map(|attribute| tokens(attribute.syntax()).join(" "))
            .collect();
        attributes
            .iter()
            .any(|attribute| attribute.contains("macro_use"))
            .then(|| format!("{} {name}", attributes.join(" ")))
    };
    let given = |node: SyntaxNode| {
        if let Some(module) = ast::Module::cast(node.clone()) {
            return brings(&module, format!("mod {}", module.name()?.text()));
        }
        if let Some(import) = ast::ExternCrate::cast(node.clone()) {
            return brings(
                &import,
                format!("extern crate {}", import.name_ref()?.text()),
            );
        }
        let decisive = if let Some(rules) = ast::MacroRules::cast(node.clone()) {
            decides(rules.name()?.text())
        } else {
            let tree = ast::UseTree::cast(node.clone())?;
            if tree.use_tree_list().is_some() || tree.star_token().is_some() {
                return None;
            }
            match tree.rename() {
                Some(rename) => decides(rename.name()?.text()),
                // Modules and functions are called `format` too.
                None => {
                    let name = tree.path()?.segment()?.name_ref()?;
                    name.text() != "format" && decides(name.text())
                }
            }
        };
        decisive.then(|| tokens(&node).join(" "))
    };
    let root = parse.tree();
    root.syntax()
        .descendants()
        .filter_map(|node| Some((given(node.clone())?, node)))
        .filter(|(_, node)| !node.ancestors().any(|around| is_gated(&around)))
        .map(|(item, _)| item)
        .collect()
}

/// Whether `item` is a `use` of the standard library. A module of the
/// workspace may have the name of one of its crates; `own_modules` keeps the
/// answer for each.
fn is_standard(item: &str, own_modules: &mut BTreeMap<String, bool>, index: &RustIndex) -> bool {
    let Some(path) = item.strip_prefix("use ") else {
        return false;
    };
    let root = path.trim_start_matches("::").split("::").next();
    root.filter(|root| matches!(*root, "std" | "core" | "alloc"))
        .is_some_and(|root| {
            !*own_modules.entry(root.to_string()).or_insert_with(|| {
                let modules = [format!("mod {root}"), format!("mod r#{root}")];
                let mut files = index.files().iter();
                files.any(|(_, facts)| modules.iter().any(|name| facts.source.contains(name)))
            })
        })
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
            Some(before) => with_tests_of(before, &facts.source).unwrap_or_else(|| before.clone()),
            None => facts.source.to_string(),
        };
        sources.push((path.clone(), source.into_bytes()));
    }
    let mut old = build_analysis_index_from_loaded_files(root, &sources, &[])
        .ok()?
        .index;
    old.adopt_doctests_of(index);
    // Nothing is edited in the old project, so a followed name counts there.
    let syntax = OwnerPinSyntax::default().with_edited_files(EditedFiles::none());
    syntax.prime_workspace_macro_scan(&old);
    prime_call_identity_shapes(&old);
    Some((old, syntax))
}

/// `before` with the tests of `after` in place of its own, each in the module
/// it stands in. A test in a module that `before` lacks is left out.
fn with_tests_of(before: &str, after: &str) -> Option<String> {
    let old = parse_clean_source_file_memoized(before)?.tree();
    let new = parse_clean_source_file_memoized(after)?.tree();
    // Where the text of `before` changes: a removed range, or a place to add.
    let mut edits: Vec<(usize, usize, String)> = tests_in(old.syntax())
        .iter()
        .map(|item| {
            let range = item.text_range();
            (range.start().into(), range.end().into(), String::new())
        })
        .collect();
    for item in tests_in(new.syntax()) {
        let place = enclosing(&item);
        let end = if let Some((module_name, around)) = place.split_first() {
            let mut modules = old
                .syntax()
                .descendants()
                .filter_map(ast::Module::cast)
                .filter(|module| {
                    module
                        .name()
                        .is_some_and(|name| name.text() == *module_name)
                        && enclosing(module.syntax()) == around
                })
                .filter_map(|module| module.item_list()?.syntax().last_token());
            match (modules.next(), modules.next()) {
                (Some(brace), None) => brace.text_range().start().into(),
                _ => continue,
            }
        } else {
            before.len()
        };
        edits.push((end, end, format!("\n{}\n", item.text())));
    }
    // Stable, so the tests of one module keep their order.
    edits.sort_by_key(|(start, end, _)| (*start, *end));
    let mut text = String::new();
    let mut at = 0;
    for (start, end, added) in edits {
        // A module that is a test itself is gone with all it holds.
        if start < at {
            continue;
        }
        text.push_str(before.get(at..start)?);
        text.push_str(&added);
        at = end;
    }
    text.push_str(before.get(at..)?);
    Some(text)
}

/// Whether `item` stands in no body, `impl` or trait.
fn stands_in_a_module(item: &SyntaxNode) -> bool {
    item.parent().is_some_and(|around| {
        ast::ItemList::can_cast(around.kind()) || ast::SourceFile::can_cast(around.kind())
    })
}

/// Whether `item` is gated on a test build before it or, for a module or a
/// file, inside it.
fn is_gated(item: &SyntaxNode) -> bool {
    let body = ast::Module::cast(item.clone()).and_then(|module| module.item_list());
    let inner = body.iter().flat_map(|body| body.syntax().children());
    let attributes = item.children().chain(inner).filter_map(ast::Attr::cast);
    attributes_require_test(attributes.map(|attribute| attribute.syntax().text().to_string()))
}

/// Whether a module around `item` is gated on a test build. A gate of the item
/// itself leaves the imports beside it in every build.
fn stands_in_a_test_only_module(item: &SyntaxNode) -> bool {
    item.ancestors().skip(1).any(|around| is_gated(&around))
}

/// The outermost items under `file` that only a test build has.
fn tests_in(file: &SyntaxNode) -> Vec<SyntaxNode> {
    let mut found: Vec<SyntaxNode> = Vec::new();
    for item in file.descendants().filter_map(ast::Item::cast) {
        let node = item.syntax();
        let inside = |outer: &SyntaxNode| outer.text_range().contains_range(node.text_range());
        if !stands_in_a_module(node) || found.last().is_some_and(inside) {
            continue;
        }
        if is_gated(node)
            || matches!(&item, ast::Item::Fn(function) if has_test_attribute(function))
        {
            found.push(node.clone());
        }
    }
    found
}

/// One way a module gives a name: a declaration or one leaf of a `use`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Route {
    name: String,
    /// The keyword of the item and the path of a `use`, or the text of a
    /// macro call.
    item: String,
    modules: Vec<String>,
    /// Those of the item and of all around it.
    attributes: Vec<String>,
}

/// The names each module of `source` gives outside test-only items.
fn routes(source: &str) -> Option<BTreeSet<Route>> {
    let parse = parse_clean_source_file_memoized(source)?;
    let root = parse.tree();
    let mut found = BTreeSet::new();
    for item in root.syntax().descendants().filter_map(ast::Item::cast) {
        let node = item.syntax();
        // An item of a body, or a macro in an expression, names nothing outside.
        if !stands_in_a_module(node) {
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
        let modules = enclosing(node);
        let attributes: Vec<String> = attributes
            .iter()
            .filter(|attribute| !is_inert(attribute) && !is_header(attribute))
            .map(text)
            .collect();
        let mut give = |name: String, item: String| {
            found.insert(Route {
                name,
                item,
                modules: modules.clone(),
                attributes: attributes.clone(),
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

/// The names one `use` tree brings, under `prefix`.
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
mod tests;
