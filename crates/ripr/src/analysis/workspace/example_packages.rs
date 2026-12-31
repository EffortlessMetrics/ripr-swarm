//! Demo programs that live as packages under `examples/` (#23450).
//!
//! `examples/todos.rs` is a Cargo example and reads as example code by its
//! place. Many workspaces keep each demo as a package of its own instead
//! (`examples/todos/src/main.rs`), or all of them as the binaries of one
//! package (`examples/src/bin/client.rs`). Nobody writes tests for either, so a
//! changed line there is no test gap.
//!
//! The name of the folder alone is not enough: a project may test its demos or
//! build on one of them. So the package must hold no test, no manifest outside
//! the folder may name a path into it, and the workspace must have a package
//! outside the folder that the demo can be a demo of. The answer only hides
//! findings, so whatever cannot be read keeps them.

use super::cargo_targets::{lexical, normalize};
use super::source_role::{SourceRole, SourceRoleContext, classify};
use crate::analysis::committed_source::{is_file_at, read_dir_at, read_source_bytes};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[cfg(test)]
#[path = "example_packages/tests.rs"]
mod tests;

const FOLDER: &str = "examples";

/// Directory entries one package may have before it counts as unread.
const MAX_ENTRIES: usize = 4_096;

/// The files among `files` that belong to a demo package and would otherwise
/// be read as production code.
pub(super) fn example_package_files(
    workspace_root: &Path,
    files: &[&Path],
    context: &SourceRoleContext,
) -> BTreeSet<PathBuf> {
    let mut packages: BTreeMap<PathBuf, bool> = BTreeMap::new();
    let mut manifests = None;
    files
        .iter()
        .filter_map(|file| {
            let relative = normalize(file);
            if !relative.iter().any(|part| part == FOLDER) || !is_built(&relative, context) {
                return None;
            }
            let package = nearest_package(workspace_root, &relative)?;
            let folder = package
                .ancestors()
                .filter(|dir| dir.file_name() == Some(OsStr::new(FOLDER)))
                .last()?
                .to_path_buf();
            let is_demo = *packages.entry(package).or_insert_with_key(|package| {
                holds_no_test(workspace_root, package) == Some(true)
                    && manifests
                        .get_or_insert_with(|| read_manifests(workspace_root))
                        .as_ref()
                        .is_some_and(|manifests| only_the_folder_uses(manifests, &folder, package))
            });
            is_demo.then_some(relative)
        })
        .collect()
}

/// Whether `file` is code Cargo builds outside its test layouts, by its place
/// or because a manifest names it.
fn is_built(file: &Path, context: &SourceRoleContext) -> bool {
    match classify(file) {
        SourceRole::ProductionSubject => true,
        SourceRole::FixtureOrReceiptEvidence => {
            context.build_scripts.contains(file)
                || context.declared_production_sources.contains(file)
        }
        _ => false,
    }
}

fn nearest_package(workspace_root: &Path, file: &Path) -> Option<PathBuf> {
    file.ancestors()
        .skip(1)
        .find(|dir| is_file_at(&workspace_root.join(dir).join("Cargo.toml")))
        .map(Path::to_path_buf)
}

/// `None` when the package could not be read whole.
fn holds_no_test(workspace_root: &Path, package: &Path) -> Option<bool> {
    let mut pending = vec![package.to_path_buf()];
    let mut entries = 0usize;
    while let Some(directory) = pending.pop() {
        for entry in read_dir_at(&workspace_root.join(&directory)).ok()? {
            let entry = entry.ok()?;
            entries += 1;
            if entries > MAX_ENTRIES {
                return None;
            }
            let path = entry.path();
            let name = path.file_name()?;
            let relative = directory.join(name);
            let kind = entry.file_type().ok()?;
            if kind.is_symlink() {
                // A linked licence text holds no code; a folder or a Rust
                // file might.
                let no_code = relative.extension().is_some_and(|ending| ending != "rs")
                    || name == "LICENSE"
                    || name == "README";
                if !no_code || workspace_root.join(&relative).is_dir() {
                    return None;
                }
            } else if kind.is_dir() {
                if name == "tests" {
                    return Some(false);
                }
                let another_package =
                    is_file_at(&workspace_root.join(&relative).join("Cargo.toml"));
                if !another_package && name != "target" && name != ".git" {
                    pending.push(relative);
                }
            } else if relative.extension() == Some(OsStr::new("rs")) {
                let bytes = read_source_bytes(workspace_root, &relative).ok()??;
                if may_hold_a_test(std::str::from_utf8(&bytes).ok()?) {
                    return Some(false);
                }
            }
        }
    }
    Some(true)
}

/// Whether `text` may declare a test: an attribute or macro whose name holds
/// `test` (`#[tokio::test]`, `#[cfg(test)]`, `proptest!`), a module named for
/// one, `quickcheck`, or a code block in a doc comment.
fn may_hold_a_test(text: &str) -> bool {
    let is_word = |ch: char| ch == '_' || crate::analysis::is_name_letter(ch);
    text.contains("```")
        || text.contains("quickcheck")
        || text.match_indices("test").any(|(at, _)| {
            let line = text[..at].rsplit('\n').next().unwrap_or_default();
            let before = line.trim_end_matches(is_word);
            let after = text[at..].trim_start_matches(is_word);
            // `test` alone on a line or between brackets may be an operand of
            // a `cfg` that spans lines.
            let operand = matches!(before.trim_end().chars().last(), None | Some('(' | ','))
                && after.trim_start().starts_with([')', ',']);
            operand
                || before.contains("#[")
                || before.contains("cfg")
                || before.trim_end().ends_with("mod")
                || after
                    .strip_prefix('!')
                    .is_some_and(|call| call.trim_start().starts_with(['(', '[', '{']))
        })
}

/// Every manifest of the workspace by its directory, or `None` when one could
/// not be read.
fn read_manifests(workspace_root: &Path) -> Option<Vec<(PathBuf, toml::Table)>> {
    let mut manifests = Vec::new();
    for directory in super::target_manifest_directories(workspace_root)? {
        let file = directory.join("Cargo.toml");
        if let Some(bytes) = read_source_bytes(workspace_root, &file).ok()? {
            let manifest = std::str::from_utf8(&bytes).ok()?.parse().ok()?;
            manifests.push((directory, manifest));
        }
    }
    Some(manifests)
}

/// Whether some package stands outside `folder`, and no manifest out there
/// names a path into `package`.
fn only_the_folder_uses(
    manifests: &[(PathBuf, toml::Table)],
    folder: &Path,
    package: &Path,
) -> bool {
    let outside: Vec<_> = manifests
        .iter()
        .filter(|(directory, _)| !directory.starts_with(folder))
        .collect();
    outside
        .iter()
        .any(|(_, manifest)| manifest.contains_key("package"))
        && !outside.iter().any(|(directory, manifest)| {
            manifest
                .values()
                .any(|value| names_a_path_into(value, directory, package))
        })
}

fn names_a_path_into(value: &toml::Value, directory: &Path, package: &Path) -> bool {
    match value {
        toml::Value::Table(table) => table.iter().any(|(key, value)| match value.as_str() {
            Some(path) => {
                key == "path" && {
                    let path = directory.join(path);
                    path.is_absolute() || lexical(&normalize(&path)).starts_with(package)
                }
            }
            None => names_a_path_into(value, directory, package),
        }),
        toml::Value::Array(values) => values
            .iter()
            .any(|value| names_a_path_into(value, directory, package)),
        _ => false,
    }
}
