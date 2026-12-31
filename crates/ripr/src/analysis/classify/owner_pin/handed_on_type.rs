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
//!
//! A free function follows the same rule ([`function_is_handed_on`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::super::macro_item_names::macro_may_define_item_named;
use super::super::reveal::flattened_use_paths;
use super::{
    FunctionContainer, RustIndex, extern_crate_bound_names, library_declares_value_named,
    library_export_summary, reexports_library_module, strip_raw, target_root, type_name_counts,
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
    follow(library, name, index).is_some_and(|way| {
        way.types == 1 && way.libraries.contains(owner_root) && passed.is_disjoint(&way.outside)
    })
}

/// #23667: the names that a path through `library` may not pass when it ends
/// in the free function `name` of `owner_file`; any other such path in code
/// that compiles names that function. `None` when something else on the way
/// may supply an item of the name.
pub(in crate::analysis::classify) fn function_is_handed_on(
    library: &Path,
    name: &str,
    owner_file: &Path,
    index: &RustIndex,
) -> Option<BTreeSet<String>> {
    let way = follow(library, name, index)?;
    if way.types != 0 || way.value {
        return None;
    }
    let functions = index.functions();
    let mut declared = index
        .call_identity_memos
        .function_positions_named(index, name)
        .iter()
        .map(|&position| &functions[position])
        .filter(|function| {
            matches!(function.item.container, FunctionContainer::Free)
                && target_root(&function.file, index, &BTreeSet::new())
                    .is_none_or(|root| way.libraries.contains(&root))
        });
    let sole = declared.next()?;
    (declared.next().is_none() && sole.file == owner_file).then_some(way.outside)
}

/// What the public re-exports of a library lead to.
struct Way {
    /// The workspace libraries, by crate root.
    libraries: BTreeSet<PathBuf>,
    /// The names under which one of them hands on an outside crate, module or
    /// item.
    outside: BTreeSet<String>,
    /// How many types of the asked name they declare.
    types: usize,
    /// Whether one of them declares a constant or static of the name.
    value: bool,
}

/// Follows the public re-exports of `library`. `None` when an item called
/// `name` may come from outside, from a macro, or from a rename.
fn follow(library: &Path, name: &str, index: &RustIndex) -> Option<Way> {
    let libraries = index.member_crates.library_root_files()?;
    let mut waiting: Vec<PathBuf> = vec![library.to_path_buf()];
    let mut way = Way {
        libraries: BTreeSet::new(),
        outside: BTreeSet::new(),
        types: 0,
        value: false,
    };
    while let Some(root) = waiting.pop() {
        if !way.libraries.insert(root.clone()) {
            continue;
        }
        index.files().get(&root)?;
        let summary = index
            .member_crates
            .library_export_summary(&root, || library_export_summary(index, &root));
        if summary.always_exports {
            return None;
        }
        way.value |= library_declares_value_named(&summary, name);
        for masked in &summary.masked_files {
            if macro_may_define_item_named(masked, name) {
                return None;
            }
            way.outside
                .extend(extern_crate_bound_names(masked).map(|bound| strip_raw(bound).to_string()));
            way.types += type_name_counts::declared_type_names(masked)
                .into_iter()
                .filter(|declaration| *declaration == name)
                .count();
        }
        for statement in &summary.public_uses {
            let local = reexports_library_module(statement, &summary.modules);
            // The summary keeps a declaration without its `;`.
            for import in flattened_use_paths(&format!("{statement};")) {
                let path = segments(&import.path);
                let (first, last) = (path.first()?, path.last()?);
                let bound = import.alias.as_deref().map_or(last.as_str(), strip_raw);
                if bound == name && last != name {
                    return None;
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
                    None if bound == "*" || bound == name => return None,
                    None => {
                        way.outside.insert(bound.to_string());
                    }
                }
            }
        }
    }
    Some(way)
}

/// The segments of an import path, `*` for a glob, without a closing `self`.
fn segments(path: &str) -> Vec<String> {
    path.trim_start_matches("::")
        .trim_end_matches("::self")
        .split("::")
        .map(|segment| strip_raw(segment.trim()).to_string())
        .collect()
}
