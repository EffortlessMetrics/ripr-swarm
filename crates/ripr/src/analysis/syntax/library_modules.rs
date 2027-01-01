//! Unambiguous Rust module declarations. Every inline parent must be active
//! in the same build to grant a file a positive route.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ra_ap_syntax::{
    AstNode, SyntaxKind,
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

/// Manifest-side libraries may also name files with an explicit path. A
/// directory-name exception needs the ordinary module layout at every step.
#[derive(Clone, Copy)]
pub(crate) enum ModuleBuild {
    ManifestLibrary,
    Production,
    Test,
    TestRoot,
    /// Check a second route to a finite set of already discovered files.
    /// This never provides directory membership or an edit location.
    ExistingTest,
}

/// One library file and the directories its declarations resolve from.
pub(crate) struct LibraryFile {
    pub(crate) source: String,
    pub(crate) directory: PathBuf,
    pub(crate) default_directory: PathBuf,
}

/// The active module files each of `files` declares, in order, or `None`
/// for one that does not parse or may not be built. One check walks the same
/// library for each inventory it prepares, so an answer is kept for the run's
/// memo scope. Files without one are parsed on the rayon workers.
pub(crate) fn library_module_paths(
    files: &[LibraryFile],
    build: ModuleBuild,
) -> Vec<Option<Vec<LibraryModulePath>>> {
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
            discriminator: build as usize,
            extra: directories,
            source: &file.source,
        })
        .collect();
    run_memo::memoize_many_with(Product::LibraryModulePaths, &queries, |query| {
        let file = by_directories.get(query.extra)?;
        read_library_module_paths(
            query.source,
            &file.directory,
            &file.default_directory,
            build,
        )
    })
}

fn read_library_module_paths(
    source: &str,
    directory: &Path,
    default_directory: &Path,
    build: ModuleBuild,
) -> Option<Vec<LibraryModulePath>> {
    #[cfg(test)]
    FILES_READ_HERE.with(|count| count.set(count.get() + 1));
    let file = parse_clean_source_file(source)?.tree();
    let build = if matches!(build, ModuleBuild::TestRoot) {
        if file.attrs().any(disables_libtest) {
            return None;
        }
        ModuleBuild::Test
    } else {
        build
    };
    active_attributes(file.attrs(), build)?;
    let mut paths = Vec::new();
    collect(
        file.items(),
        directory,
        default_directory,
        build,
        &mut paths,
    );
    Some(paths)
}

/// A crate with its own entry point need not run any of its tests. Use
/// parsed attributes so strings and comments cannot move that boundary.
fn disables_libtest(attr: ast::Attr) -> bool {
    match super::module_ancestors::attribute_name(&attr).as_str() {
        "no_main" => true,
        "cfg_attr" => attr.meta().is_none_or(|meta| {
            crate::analysis::facts::cfg_predicates::attribute_may_introduce(
                &format!("#[{}]", meta.syntax().text()),
                "no_main",
            )
        }),
        _ => false,
    }
}

fn active_attributes(
    attrs: impl Iterator<Item = ast::Attr>,
    build: ModuleBuild,
) -> Option<Vec<String>> {
    attrs
        .map(|attr| {
            // Inner attributes of a module guard its items just like outer ones.
            // A comment in `#[path /* ... */ = "..."]` is whitespace, never
            // part of the attribute name. A slash inside a literal stays put.
            let mut attribute = String::from("#[");
            for token in attr
                .meta()?
                .syntax()
                .descendants_with_tokens()
                .filter_map(|e| e.into_token())
            {
                if token.kind() == SyntaxKind::COMMENT {
                    attribute.push(' ');
                } else {
                    attribute.push_str(token.text());
                }
            }
            attribute.push(']');
            (attribute_build_availability(
                &attribute,
                matches!(build, ModuleBuild::Test | ModuleBuild::ExistingTest),
            ) == Some(true))
            .then_some(attribute)
        })
        .collect()
}

fn collect(
    items: impl Iterator<Item = ast::Item>,
    directory: &Path,
    default_directory: &Path,
    build: ModuleBuild,
    paths: &mut Vec<LibraryModulePath>,
) {
    for item in items {
        let ast::Item::Module(module) = item else {
            continue;
        };
        let Some(attributes) = active_attributes(ast::attrs_including_inner(&module), build) else {
            continue;
        };
        let Some(name) = module.name() else { continue };
        let path = match path_target_from_attributes(&attributes) {
            ModulePathTarget::Default => LibraryModulePath::Default(
                default_directory.join(name.text().trim_start_matches("r#")),
            ),
            ModulePathTarget::Literal(target)
                if matches!(
                    build,
                    ModuleBuild::ManifestLibrary | ModuleBuild::ExistingTest
                ) =>
            {
                LibraryModulePath::Literal(directory.join(target))
            }
            ModulePathTarget::Literal(_) | ModulePathTarget::Unknown => continue,
        };
        if let Some(inline) = module.item_list() {
            // Within an inline module both literal and default declarations
            // resolve from its effective directory, including a path override.
            let (LibraryModulePath::Default(dir) | LibraryModulePath::Literal(dir)) = path;
            collect(inline.items(), &dir, &dir, build, paths);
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
