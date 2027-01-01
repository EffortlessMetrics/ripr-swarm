//! A directory name shared by a tool and a Rust module (#23710). Only the
//! exact files declared from a Cargo root may cross a directory exclusion.
//! Neither a nearby module nor a co-located Cargo cache grants a subtree.
use super::{
    declared_modules, lexical, nearest_manifest_dir, normalize, production_roots, read_manifest,
    running_test_roots,
};
use crate::analysis::syntax::{ModuleBuild, run_memo};
use crate::analysis::workspace::{SourceRole, is_regular_source_below_root};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// Whether the relative Rust file has an ordinary module route through a
/// directory with one of these names. The path-only rules stay conservative.
pub(crate) fn is_declared_directory_module(root: &Path, file: &Path, names: &[&str]) -> bool {
    file.ancestors().skip(1).any(|dir| {
        dir.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| names.contains(&name))
            && directory_modules(root, dir).contains_key(file)
    })
}

/// Workspace-relative members of a source directory, under the run's
/// committed-source view. Unlike the syntax facts, membership depends on
/// which files exist, so it must not survive the run.
pub(in crate::analysis::workspace) fn directory_modules(
    root: &Path,
    relative: &Path,
) -> Arc<BTreeMap<PathBuf, SourceRole>> {
    run_memo::memoize_with(
        run_memo::Product::DirectoryModules,
        0,
        &format!("{root:?}"),
        &format!("{relative:?}"),
        || Arc::new(collect(root, relative)),
    )
}

fn collect(root: &Path, relative: &Path) -> BTreeMap<PathBuf, SourceRole> {
    let mut files = BTreeMap::new();
    if !relative
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        return files;
    }
    let floor = lexical(&normalize(root));
    let dir = floor.join(relative);
    let Some(package) = nearest_manifest_dir(&floor, &dir) else {
        return files;
    };
    // Keep ordinary package-level fixtures, dependencies and Cargo targets
    // out. A flat library can share its own target/ with Cargo's cache.
    if dir.parent() == Some(package.as_path()) && !dir.ends_with("target") {
        return files;
    }
    let regular = |file: &Path| {
        file.strip_prefix(&floor)
            .is_ok_and(|path| is_regular_source_below_root(root, path))
    };
    if !regular(&package.join("Cargo.toml")) {
        return files;
    }
    let Ok((text, manifest)) = read_manifest(root, &package) else {
        return files;
    };
    let mut extend = |entry: &Path, build| {
        let entry = lexical(entry);
        if !entry.starts_with(&package)
            || !entry
                .parent()
                .is_some_and(|base| base != dir && dir.starts_with(base))
        {
            return;
        }
        let reached = declared_modules(root, &entry, None, regular, Some(&dir), build);
        for file in reached.iter().filter(|file| file.starts_with(&dir)) {
            let Ok(relative) = file.strip_prefix(&floor) else {
                continue;
            };
            if matches!(build, ModuleBuild::Production) {
                files.insert(relative.to_path_buf(), SourceRole::ProductionSubject);
            } else {
                files
                    .entry(relative.to_path_buf())
                    .or_insert(SourceRole::TestEvidence);
            }
        }
    };
    for entry in production_roots(root, &manifest, &package) {
        // Never splice part of a test build into a production route.
        extend(&entry, ModuleBuild::Production);
        extend(&entry, ModuleBuild::Test);
    }
    if dir.starts_with(package.join("tests")) {
        for entry in running_test_roots(root, &manifest, &text, &package) {
            extend(&entry, ModuleBuild::Test);
        }
    }
    // Explicit tests and benches already win in classify_with. A layout
    // exception must not turn an explicit example into a production target.
    let mut examples = BTreeSet::new();
    super::collect_explicit_paths(manifest.get("example"), &package, &mut examples);
    for example in examples {
        if let Ok(relative) = example.strip_prefix(&floor)
            && let Some(role) = files.get_mut(relative)
        {
            *role = SourceRole::ExampleEvidence;
        }
    }
    files
}
