//! Unambiguous file declarations of a manifest-side library. A positive
//! inventory grant needs a known production route through every inline parent.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ra_ap_syntax::{
    AstNode,
    ast::{self, HasAttrs, HasModuleItem, HasName},
};

use super::run_memo::{self, MemoQuery, Product};
use super::{parse_clean_source_file, ra::path_target_from_attributes};
use crate::analysis::facts::{ModulePathTarget, cfg_predicates::attribute_build_availability};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LibraryModulePath {
    Default(PathBuf),
    Literal(PathBuf),
}

/// One library file and the directories its declarations resolve from.
pub(crate) struct LibraryFile {
    pub(crate) source: String,
    pub(crate) directory: PathBuf,
    pub(crate) default_directory: PathBuf,
}

/// The production module files each of `files` declares, in order, or `None`
/// for one that does not parse or may not be built. One check walks the same
/// library for each inventory it prepares, so an answer is kept for the run's
/// memo scope. Files without one are parsed on the rayon workers.
pub(crate) fn library_module_paths(files: &[LibraryFile]) -> Vec<Option<Vec<LibraryModulePath>>> {
    // `Debug` escapes what a lossy conversion would merge, so two directories
    // never share an entry.
    let directories: Vec<String> = files
        .iter()
        .map(|file| format!("{:?} {:?}", file.directory, file.default_directory))
        .collect();
    let by_directories: HashMap<&str, &LibraryFile> =
        directories.iter().map(String::as_str).zip(files).collect();
    let queries: Vec<MemoQuery<'_>> = files
        .iter()
        .zip(&directories)
        .map(|(file, directories)| MemoQuery {
            discriminator: 0,
            extra: directories,
            source: &file.source,
        })
        .collect();
    run_memo::memoize_many_with(Product::LibraryModulePaths, &queries, |query| {
        let file = by_directories.get(query.extra)?;
        read_library_module_paths(query.source, &file.directory, &file.default_directory)
    })
}

fn read_library_module_paths(
    source: &str,
    directory: &Path,
    default_directory: &Path,
) -> Option<Vec<LibraryModulePath>> {
    #[cfg(test)]
    FILES_READ_HERE.with(|count| count.set(count.get() + 1));
    let file = parse_clean_source_file(source)?.tree();
    production_attributes(file.attrs())?;
    let mut paths = Vec::new();
    collect(file.items(), directory, default_directory, &mut paths);
    Some(paths)
}

fn production_attributes(attrs: impl Iterator<Item = ast::Attr>) -> Option<Vec<String>> {
    attrs
        .map(|attr| {
            // Inner attributes of a module guard its items just like outer ones.
            let attribute = format!("#[{}]", attr.meta()?.syntax().text());
            (attribute_build_availability(&attribute, false) == Some(true)).then_some(attribute)
        })
        .collect()
}

fn collect(
    items: impl Iterator<Item = ast::Item>,
    directory: &Path,
    default_directory: &Path,
    paths: &mut Vec<LibraryModulePath>,
) {
    for item in items {
        let ast::Item::Module(module) = item else {
            continue;
        };
        let Some(attributes) = production_attributes(ast::attrs_including_inner(&module)) else {
            continue;
        };
        let Some(name) = module.name() else { continue };
        let path = match path_target_from_attributes(&attributes) {
            ModulePathTarget::Default => LibraryModulePath::Default(
                default_directory.join(name.text().trim_start_matches("r#")),
            ),
            ModulePathTarget::Literal(target) => LibraryModulePath::Literal(directory.join(target)),
            ModulePathTarget::Unknown => continue,
        };
        if let Some(inline) = module.item_list() {
            // Within an inline module both literal and default declarations
            // resolve from its effective directory, including a path override.
            let (LibraryModulePath::Default(dir) | LibraryModulePath::Literal(dir)) = path;
            collect(inline.items(), &dir, &dir, paths);
        } else {
            paths.push(path);
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Library files parsed on this thread.
    static FILES_READ_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests;
