//! Workspace walk pruning: gitignored trees and nested Git checkouts (#20757).
//!
//! Discovery walks the disk without applying `.gitignore`, so ignored agent
//! worktrees and nested repositories could inflate the Rust file index and
//! trip `diff_scope_oversized`. One batched `git status` supplies ignored
//! directory prefixes; manifest-declared target paths stay reachable (#20226).

use super::DEFAULT_IGNORED_DIRS;
use crate::analysis::syntax::{LibraryModulePath, library_module_paths};
use crate::analysis::workspace::cargo_targets;
use crate::config::workspace_member_package_dirs;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

thread_local! {
    static COMMAND_WALK_PRUNE: RefCell<HashMap<PathBuf, Arc<WalkPrune>>> =
        RefCell::new(HashMap::new());
}

pub(crate) fn clear_command_walk_prune_cache() {
    COMMAND_WALK_PRUNE.with(|cache| cache.borrow_mut().clear());
}

/// Cap manifest enumeration separate from the main discovery budget.
const MAX_MANIFEST_WALK_ENTRIES: usize = 50_000;

const PYTHON_VENDOR_DIRS: &[&str] = &[
    ".venv",
    "venv",
    ".tox",
    ".nox",
    "site-packages",
    "__pycache__",
    ".mypy_cache",
    ".pytest_cache",
];

const PATH_DEPENDENCY_SECTIONS: &[&str] =
    &["dependencies", "dev-dependencies", "build-dependencies"];

/// Prune rules loaded once per workspace walk.
pub(crate) struct WalkPrune {
    workspace_root: PathBuf,
    ignored_directories: Vec<String>,
    admit_paths: BTreeSet<String>,
    linked_package_roots: BTreeSet<String>,
}

impl WalkPrune {
    /// Reuse one loaded ruleset per workspace root for the current run memo
    /// scope; outside a scope reuse the same answer for the rest of the
    /// command (#20757).
    pub(crate) fn shared(workspace_root: &Path) -> Arc<Self> {
        let workspace_root =
            std::path::absolute(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
        if crate::analysis::syntax::run_memo::scope_active() {
            return crate::analysis::syntax::run_memo::memoize(
                crate::analysis::syntax::run_memo::Product::WalkPruneRules,
                0,
                &format!("{workspace_root:?}"),
                || Arc::new(Self::load_uncached(&workspace_root)),
            );
        }
        COMMAND_WALK_PRUNE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if let Some(existing) = cache.get(&workspace_root) {
                return existing.clone();
            }
            let loaded = Arc::new(Self::load_uncached(&workspace_root));
            cache.insert(workspace_root.clone(), Arc::clone(&loaded));
            loaded
        })
    }

    fn load_uncached(workspace_root: &Path) -> Self {
        let linked_package_roots = linked_package_directory_roots(workspace_root);
        let ignored_directories =
            crate::analysis::committed_source::git_ignored_directory_prefixes(workspace_root)
                .unwrap_or_default();
        let mut admit_paths = BTreeSet::new();
        if !ignored_directories.is_empty() {
            let manifest_dirs =
                discover_manifest_dirs(workspace_root, &ignored_directories, &linked_package_roots);
            admit_paths.extend(explicit_admit_paths(workspace_root, &manifest_dirs));
            admit_paths.extend(module_declared_admit_paths(
                workspace_root,
                &ignored_directories,
            ));
        }
        Self {
            workspace_root: workspace_root.to_path_buf(),
            ignored_directories,
            admit_paths,
            linked_package_roots,
        }
    }

    /// Whether to skip descending into `dir` during discovery.
    ///
    /// `relative` is repo-relative to `workspace_root` (empty for the root).
    pub(crate) fn skip_directory(&self, relative: &Path, dir: &Path) -> bool {
        let Some(relative) = relative.to_str().map(normalize_slashes) else {
            return true;
        };
        if self.nested_git_blocks_walk(dir, &relative) {
            return true;
        }
        if relative.is_empty() {
            return false;
        }
        if !self
            .ignored_directories
            .iter()
            .any(|ignored| path_under(ignored, &relative))
        {
            return false;
        }
        if linked_package_covers(&self.linked_package_roots, &relative) {
            return false;
        }
        !self
            .admit_paths
            .iter()
            .any(|admit| path_under(&relative, admit))
    }

    fn nested_git_blocks_walk(&self, dir: &Path, relative: &str) -> bool {
        if !is_nested_git_repository(&self.workspace_root, dir) {
            return false;
        }
        !self.linked_package_roots.contains(relative)
    }
}

fn normalize_slashes(path: &str) -> String {
    path.replace('\\', "/")
}

fn path_under(directory: &str, path: &str) -> bool {
    path == directory
        || path
            .strip_prefix(directory)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn linked_package_covers(roots: &BTreeSet<String>, relative: &str) -> bool {
    roots.iter().any(|root| path_under(root, relative))
}

fn is_nested_git_repository(workspace_root: &Path, dir: &Path) -> bool {
    if dir == workspace_root {
        return false;
    }
    let marker = dir.join(".git");
    let Ok(metadata) = std::fs::symlink_metadata(&marker) else {
        return false;
    };
    if metadata.is_dir() && !metadata.file_type().is_symlink() {
        return true;
    }
    if metadata.is_file() {
        return !is_submodule_git_pointer(&marker);
    }
    false
}

fn is_vendored_dir(path: &Path, name: &str) -> bool {
    PYTHON_VENDOR_DIRS.contains(&name) || path.join("pyvenv.cfg").is_file()
}

/// Submodule checkouts use a `.git` file pointing at `.git/modules/...`.
fn is_submodule_git_pointer(marker: &Path) -> bool {
    const POINTER_CAP: u64 = 4096;
    let Ok(metadata) = std::fs::symlink_metadata(marker) else {
        return false;
    };
    if !metadata.is_file() || metadata.len() > POINTER_CAP {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(marker) else {
        return false;
    };
    let Some(target) = text.trim().strip_prefix("gitdir:") else {
        return false;
    };
    target
        .trim()
        .split(['/', '\\'])
        .any(|component| component == "modules")
}

fn workspace_relative_key(workspace_root: &Path, path: &Path) -> Option<String> {
    cargo_targets::workspace_relative_target_key(workspace_root, path)
}

fn dependency_path_literal(dependency: &toml::Value) -> Option<&str> {
    match dependency {
        toml::Value::Table(table) => table.get("path").and_then(|value| value.as_str()),
        toml::Value::String(path) => Some(path.as_str()),
        _ => None,
    }
}

fn collect_path_dependency_roots_from_manifest(
    workspace_root: &Path,
    manifest_dir: &Path,
    out: &mut BTreeSet<String>,
) {
    let Ok(text) = crate::bounded_input::read_metadata_toml(manifest_dir.join("Cargo.toml")) else {
        return;
    };
    let Ok(value) = toml::from_str::<toml::Value>(&text) else {
        return;
    };
    for section in PATH_DEPENDENCY_SECTIONS {
        let Some(table) = value.get(section).and_then(|entry| entry.as_table()) else {
            continue;
        };
        for dependency in table.values() {
            let Some(path) = dependency_path_literal(dependency) else {
                continue;
            };
            let path = path.trim();
            if path.is_empty() {
                continue;
            }
            if let Some(key) = workspace_relative_key(workspace_root, &manifest_dir.join(path)) {
                out.insert(key);
            }
        }
    }
}

fn linked_package_directory_roots(workspace_root: &Path) -> BTreeSet<String> {
    let mut roots = BTreeSet::new();
    collect_path_dependency_roots_from_manifest(workspace_root, workspace_root, &mut roots);
    for member in workspace_member_package_dirs(workspace_root) {
        roots.insert(member.clone());
        let member_dir = workspace_root.join(&member);
        if member_dir.is_dir() {
            collect_path_dependency_roots_from_manifest(workspace_root, &member_dir, &mut roots);
        }
    }
    roots
}

/// Production `mod` declarations from tracked sources, including targets that
/// live under gitignored directories the inventory must still read.
fn module_declared_admit_paths(
    workspace_root: &Path,
    ignored_directories: &[String],
) -> BTreeSet<String> {
    let Ok(text) = crate::bounded_input::read_metadata_toml(workspace_root.join("Cargo.toml")) else {
        return BTreeSet::new();
    };
    let targets = cargo_targets::declared_targets_from_manifest(&text, workspace_root);
    let mut admits = BTreeSet::new();
    let mut stack: Vec<PathBuf> = targets
        .production_roots
        .into_iter()
        .filter(|path| path.is_file())
        .filter(|path| {
            let relative = path
                .strip_prefix(workspace_root)
                .ok()
                .and_then(|child| child.to_str())
                .map(normalize_slashes)
                .unwrap_or_default();
            !ignored_directories
                .iter()
                .any(|ignored| path_under(ignored, &relative))
        })
        .collect();
    while let Some(file) = stack.pop() {
        let Ok(source) = std::fs::read_to_string(&file) else {
            continue;
        };
        let directory = file.parent().unwrap_or(workspace_root);
        let default_directory = directory;
        let Some(declared) =
            library_module_paths(&source, directory, default_directory)
        else {
            continue;
        };
        for path in declared {
            for candidate in module_path_candidates(&path) {
                if let Some(key) = workspace_relative_key(workspace_root, &candidate) {
                    admits.insert(key);
                }
                if candidate.is_file() {
                    stack.push(candidate);
                }
            }
        }
    }
    admits
}

fn module_path_candidates(path: &LibraryModulePath) -> Vec<PathBuf> {
    let base = match path {
        LibraryModulePath::Default(dir) | LibraryModulePath::Literal(dir) => dir.clone(),
    };
    let mut candidates = Vec::new();
    let rs = if base.extension().is_some() {
        base.clone()
    } else {
        base.with_extension("rs")
    };
    if rs.is_file() {
        candidates.push(rs);
    }
    let mod_rs = if base.extension().is_some() {
        base.parent()
            .map(|parent| parent.join("mod.rs"))
            .unwrap_or_else(|| base.with_extension("rs"))
    } else {
        base.join("mod.rs")
    };
    if mod_rs.is_file() {
        candidates.push(mod_rs);
    }
    candidates
}

fn explicit_admit_paths(workspace_root: &Path, manifest_dirs: &[PathBuf]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for manifest_dir in manifest_dirs {
        let Ok(text) = crate::bounded_input::read_metadata_toml(manifest_dir.join("Cargo.toml"))
        else {
            continue;
        };
        let targets = cargo_targets::declared_targets_from_manifest(&text, manifest_dir);
        let mut paths = BTreeSet::new();
        paths.extend(targets.tests);
        paths.extend(targets.benches);
        paths.extend(targets.production_roots);
        if let Some(build) = targets.build_script {
            paths.insert(build);
        }
        for path in paths {
            if let Some(key) = workspace_relative_key(workspace_root, &path) {
                out.insert(key);
            }
        }
    }
    out
}

/// Find package manifests while skipping gitignored and nested-git trees so
/// a large ignored worktree cannot dominate manifest enumeration.
fn discover_manifest_dirs(
    workspace_root: &Path,
    ignored_directories: &[String],
    linked_package_roots: &BTreeSet<String>,
) -> Vec<PathBuf> {
    let mut found = BTreeSet::new();
    let mut stack = vec![workspace_root.to_path_buf()];
    let mut visited_entries = 0usize;
    while let Some(dir) = stack.pop() {
        if visited_entries > MAX_MANIFEST_WALK_ENTRIES {
            break;
        }
        let relative = dir
            .strip_prefix(workspace_root)
            .ok()
            .and_then(|child| child.to_str())
            .map(normalize_slashes)
            .unwrap_or_default();
        if is_nested_git_repository(workspace_root, &dir)
            && !linked_package_roots.contains(relative.as_str())
        {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited_entries += 1;
            if visited_entries > MAX_MANIFEST_WALK_ENTRIES {
                break;
            }
            if crate::analysis::cancellation::checkpoint().is_err() {
                return found.into_iter().collect();
            }
            let path = entry.path();
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if DEFAULT_IGNORED_DIRS.contains(&name) || is_vendored_dir(&path, name) {
                    continue;
                }
                let relative = path
                    .strip_prefix(workspace_root)
                    .ok()
                    .and_then(|child| child.to_str())
                    .map(normalize_slashes)
                    .unwrap_or_default();
                if ignored_directories
                    .iter()
                    .any(|ignored| path_under(ignored, &relative))
                    && !linked_package_covers(linked_package_roots, &relative)
                {
                    continue;
                }
                if is_nested_git_repository(workspace_root, &path)
                    && !linked_package_roots.contains(relative.as_str())
                {
                    continue;
                }
                stack.push(path);
            } else if kind.is_file() && name == "Cargo.toml" {
                let _ = found.insert(dir.clone());
            }
        }
    }
    found.into_iter().collect()
}
