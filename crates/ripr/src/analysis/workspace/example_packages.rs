//! Demo programs that live as packages under `examples/` (#23450).
//!
//! `examples/todos.rs` is a Cargo example and reads as example code by its
//! place. Many workspaces keep each demo as a package of its own instead
//! (`examples/todos/src/main.rs`), or all of them as the binaries of one
//! package (`examples/src/bin/client.rs`). Nobody writes tests for either, so a
//! changed line there is no test gap.
//!
//! The name of the folder alone is not enough: a project may test its demos or
//! build on one of them. So the package must hold no test. No manifest outside
//! the folder and no demo that holds a test may name a path into it, also not
//! through further demos, and no other source may mount one of its files
//! (`#[path = ".."]`, `include!`). The workspace must have a package outside
//! the folder that the demo can be a demo of. The answer only hides findings,
//! so whatever cannot be read keeps them.

use super::cargo_targets::{lexical, normalize};
use super::source_role::{SourceRole, SourceRoleContext, classify};
use crate::analysis::committed_source::{EntryKind, is_file_at, read_dir_at, read_source_bytes};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[cfg(test)]
#[path = "example_packages/tests.rs"]
mod tests;

const FOLDER: &str = "examples";

/// Directory entries one package may have before it counts as unread.
const MAX_ENTRIES: usize = 4_096;

/// The same for the workspace around the demos.
const MAX_WORKSPACE_ENTRIES: usize = 100_000;

/// The files among `files` that belong to a demo package and would otherwise
/// be read as production code.
pub(super) fn example_package_files(
    workspace_root: &Path,
    files: &[&Path],
    context: &SourceRoleContext,
) -> BTreeSet<PathBuf> {
    let mut packages: BTreeMap<PathBuf, bool> = BTreeMap::new();
    let mut manifests = None;
    let mut mounts = None;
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
                        .is_some_and(|manifests| {
                            only_untested_demos_use(manifests, &folder, package, |demo| {
                                holds_no_test(workspace_root, demo) == Some(true)
                            })
                        })
                    && mounts
                        .get_or_insert_with(|| read_mounts(workspace_root))
                        .as_ref()
                        .is_some_and(|mounts| !another_file_mounts(mounts, package))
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
    let manifest = read_source_bytes(workspace_root, &package.join("Cargo.toml")).ok()??;
    let manifest: toml::Table = std::str::from_utf8(&manifest).ok()?.parse().ok()?;
    if manifest.contains_key("test") {
        return Some(false);
    }
    let mut pending = vec![package.to_path_buf()];
    let mut entries = 0usize;
    while let Some(directory) = pending.pop() {
        for (relative, kind) in read_entries(workspace_root, &directory)? {
            entries += 1;
            if entries > MAX_ENTRIES {
                return None;
            }
            let name = relative.file_name()?;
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

/// The strings of the workspace's Rust files that may name another one (they
/// end in `.rs`), each with its file. `None` when a file could not be read.
fn read_mounts(workspace_root: &Path) -> Option<Vec<(PathBuf, String)>> {
    let mut mounts = Vec::new();
    let mut pending = vec![PathBuf::new()];
    let mut entries = 0usize;
    while let Some(directory) = pending.pop() {
        for (relative, kind) in read_entries(workspace_root, &directory)? {
            entries += 1;
            if entries > MAX_WORKSPACE_ENTRIES {
                return None;
            }
            let name = relative.file_name()?.to_str().unwrap_or_default();
            if kind.is_dir() {
                if !name.starts_with('.') && !matches!(name, "target" | "node_modules") {
                    pending.push(relative);
                }
            } else if kind.is_file() && relative.extension() == Some(OsStr::new("rs")) {
                let bytes = read_source_bytes(workspace_root, &relative).ok()??;
                let text = String::from_utf8_lossy(&bytes);
                mounts.extend(rust_file_names(&text).map(|name| (relative.clone(), name)));
            }
        }
    }
    Some(mounts)
}

/// The pieces between two quotes that end like a Rust file.
fn rust_file_names(text: &str) -> impl Iterator<Item = String> + '_ {
    let quoted = text.rsplit_once('"').map_or("", |(before, _)| before);
    quoted
        .split('"')
        .skip(1)
        .filter(|piece| piece.ends_with(".rs") && !piece.contains('\n'))
        .map(|piece| piece.replace('\\', "/"))
}

/// Whether a file outside `package` names one that lies in a folder called
/// like it.
fn another_file_mounts(mounts: &[(PathBuf, String)], package: &Path) -> bool {
    mounts.iter().any(|(file, named)| {
        !file.starts_with(package)
            && Path::new(named).parent().is_some_and(|folders| {
                folders
                    .iter()
                    .any(|folder| Some(folder) == package.file_name())
            })
    })
}

fn read_entries(workspace_root: &Path, directory: &Path) -> Option<Vec<(PathBuf, EntryKind)>> {
    let mut entries = Vec::new();
    for entry in read_dir_at(&workspace_root.join(directory)).ok()? {
        let entry = entry.ok()?;
        entries.push((
            directory.join(entry.path().file_name()?),
            entry.file_type().ok()?,
        ));
    }
    Some(entries)
}

/// Whether `text` may declare a test: an attribute or macro whose name holds
/// `test` (`#[tokio::test]`, `#[cfg(test)]`, `proptest!`), a module named for
/// one, `quickcheck`, or a code block in a doc comment or a text used as one.
fn may_hold_a_test(text: &str) -> bool {
    let is_word = |ch: char| ch == '_' || crate::analysis::is_name_letter(ch);
    ["```", "~~~", "doc = include_str!"]
        .iter()
        .any(|block| text.contains(block))
        || text.contains("quickcheck")
        || text.match_indices("test").any(|(at, _)| {
            let line = text[..at].rsplit('\n').next().unwrap_or_default();
            let before = line.trim_end_matches(is_word);
            let after = text[at..].trim_start_matches(is_word);
            // `test` alone on a line or between brackets may belong to an
            // attribute that spans lines.
            let operand = matches!(before.trim_end().chars().last(), None | Some('(' | ','))
                && after.trim_start().starts_with([')', ',', ']']);
            operand
                || before.replace(' ', "").contains("#[")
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

/// Whether some package stands outside `folder`, and only demos without a test
/// name a path into `package`, directly or through one another.
fn only_untested_demos_use(
    manifests: &[(PathBuf, toml::Table)],
    folder: &Path,
    package: &Path,
    holds_no_test: impl Fn(&Path) -> bool,
) -> bool {
    let mut used = vec![package];
    let mut next = 0;
    while let Some(target) = used.get(next).copied() {
        next += 1;
        for (directory, manifest) in manifests {
            if used.contains(&directory.as_path())
                || !manifest
                    .values()
                    .any(|value| names_a_path_into(value, directory, target))
            {
                continue;
            }
            if !directory.starts_with(folder) || !holds_no_test(directory) {
                return false;
            }
            used.push(directory);
        }
    }
    manifests.iter().any(|(directory, manifest)| {
        !directory.starts_with(folder) && manifest.contains_key("package")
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
