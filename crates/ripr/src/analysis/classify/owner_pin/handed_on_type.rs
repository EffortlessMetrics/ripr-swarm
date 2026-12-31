//! #23665: a type that a test imports through a second workspace library.
//!
//! `clap` is `pub use clap_builder::*;`, `ratatui` hands on modules of
//! `ratatui-core`, and their tests write `use clap::Command;`. Such an import
//! names the workspace's type when nothing on the way can bring in another
//! one of that name. The test compiles, so the import does name something, and
//! it is enough to show that nothing else can supply it: neither the library
//! the test names, nor a workspace library it hands on, may
//!
//! - re-export an outside crate by glob, or an outside item or module under a
//!   name on the import's path;
//! - rename anything to the type's name;
//! - declare a second type of that name, or write one with a macro.
//!
//! Private imports do not matter, because no other crate can name them. A
//! library whose crate root is not indexed gives no answer.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::super::macro_item_names::macro_may_define_item_named;
use super::super::reveal::flattened_use_paths;
use super::{
    RustIndex, extern_crate_bound_names, library_export_summary, reexports_library_module,
    strip_raw, target_root, type_name_counts,
};

/// The names under which `file` imports `name` from a workspace library that
/// hands on the type of the library that holds `owner_file`.
pub(super) fn library_names(
    file: &Path,
    source: &str,
    name: &str,
    owner_file: &Path,
    index: &RustIndex,
) -> Vec<String> {
    let Some(owner_root) = target_root(owner_file, index, &BTreeSet::new()) else {
        return Vec::new();
    };
    let Some(libraries) = index.member_crates.library_root_files() else {
        return Vec::new();
    };
    let imports: Vec<Vec<String>> = flattened_use_paths(source)
        .iter()
        .map(|import| segments(&import.path))
        .filter(|path| {
            path.len() > 1
                && path
                    .last()
                    .is_some_and(|last| last.as_str() == name || last == "*")
        })
        .collect();
    let mut names = Vec::new();
    for library in libraries.iter().filter(|library| **library != owner_root) {
        for krate in index.member_crates.import_names(file, library) {
            // The modules any import of the file passes on its way through
            // this library.
            let mut passed = BTreeSet::new();
            let mut imported = false;
            for path in imports.iter().filter(|path| path[0] == krate) {
                imported = true;
                passed.extend(path[1..path.len() - 1].iter().cloned());
            }
            if imported && hands_on_the_type(library, &passed, name, &owner_root, index) {
                names.push(krate);
            }
        }
    }
    names
}

fn hands_on_the_type(
    library: &Path,
    passed: &BTreeSet<String>,
    name: &str,
    owner_root: &Path,
    index: &RustIndex,
) -> bool {
    // Asked once per test, and the answer reads whole libraries.
    let question = format!("{name} of {} through {passed:?}", owner_root.display());
    !index
        .member_crates
        .may_export_foreign(library, &question, || {
            !only_the_workspace_type(library, passed, name, owner_root, index)
        })
}

fn only_the_workspace_type(
    library: &Path,
    passed: &BTreeSet<String>,
    name: &str,
    owner_root: &Path,
    index: &RustIndex,
) -> bool {
    let libraries = index.member_crates.library_root_files().unwrap_or_default();
    let mut waiting: Vec<PathBuf> = vec![library.to_path_buf()];
    let mut read = BTreeSet::new();
    let mut declared = 0usize;
    while let Some(root) = waiting.pop() {
        if !read.insert(root.clone()) {
            continue;
        }
        if index.files().get(&root).is_none() {
            return false;
        }
        let summary = index
            .member_crates
            .library_export_summary(&root, || library_export_summary(index, &root));
        if summary.always_exports {
            return false;
        }
        for masked in &summary.masked_files {
            if macro_may_define_item_named(masked, name)
                || extern_crate_bound_names(masked).any(|bound| passed.contains(strip_raw(bound)))
            {
                return false;
            }
            declared += type_name_counts::declared_type_names(masked)
                .into_iter()
                .filter(|declaration| *declaration == name)
                .count();
        }
        for statement in &summary.public_uses {
            let local = reexports_library_module(statement, &summary.modules);
            // The summary keeps a declaration without its `;`.
            for import in flattened_use_paths(&format!("{statement};")) {
                let path = segments(&import.path);
                let (Some(first), Some(last)) = (path.first(), path.last()) else {
                    return false;
                };
                let bound = import.alias.as_deref().map_or(last.as_str(), strip_raw);
                if bound == name && last != name {
                    return false;
                }
                if local {
                    continue;
                }
                let handed_on = libraries.iter().find(|library| {
                    index
                        .member_crates
                        .library_dependency_name(&root, library)
                        .as_deref()
                        == Some(first)
                });
                match handed_on {
                    Some(library) => waiting.push(library.clone()),
                    None if bound == "*" || bound == name || passed.contains(bound) => {
                        return false;
                    }
                    None => {}
                }
            }
        }
    }
    declared == 1 && read.contains(owner_root)
}

/// The segments of an import path, `*` for a glob, without a closing `self`.
fn segments(path: &str) -> Vec<String> {
    path.trim_start_matches("::")
        .trim_end_matches("::self")
        .split("::")
        .map(|segment| strip_raw(segment.trim()).to_string())
        .collect()
}
