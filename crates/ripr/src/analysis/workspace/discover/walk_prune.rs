//! Workspace walk pruning: gitignored trees and nested Git checkouts (#20757).
//!
//! Discovery walks the disk without applying `.gitignore`, so ignored agent
//! worktrees and nested repositories could inflate the Rust file index and
//! trip `diff_scope_oversized`. One batched `git status` supplies ignored
//! directory prefixes; manifest-declared target paths stay reachable (#20226).

use super::DEFAULT_IGNORED_DIRS;
use crate::analysis::workspace::cargo_targets;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Prune rules loaded once per workspace walk.
pub(crate) struct WalkPrune {
    workspace_root: PathBuf,
    ignored_directories: Vec<String>,
    admit_paths: BTreeSet<String>,
}

impl WalkPrune {
    pub(crate) fn load(workspace_root: &Path) -> Self {
        let workspace_root =
            std::path::absolute(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
        let ignored_directories =
            crate::analysis::committed_source::git_ignored_directory_prefixes(&workspace_root)
                .unwrap_or_default();
        let manifest_dirs = discover_manifest_dirs(&workspace_root, &ignored_directories);
        let admit_paths = explicit_admit_paths(&workspace_root, &manifest_dirs);
        Self {
            workspace_root,
            ignored_directories,
            admit_paths,
        }
    }

    /// Like [`Self::skip_directory`] when `dir` is absolute beneath the workspace.
    pub(crate) fn skip_absolute_directory(&self, dir: &Path) -> bool {
        let relative = dir
            .strip_prefix(&self.workspace_root)
            .map(|path| path.to_path_buf())
            .unwrap_or_else(|_| dir.to_path_buf());
        self.skip_directory(&relative, dir)
    }

    /// Whether to skip descending into `dir` during discovery.
    ///
    /// `relative` is repo-relative to `workspace_root` (empty for the root).
    pub(crate) fn skip_directory(&self, relative: &Path, dir: &Path) -> bool {
        if is_nested_git_repository(&self.workspace_root, dir) {
            return true;
        }
        let Some(relative) = relative.to_str().map(normalize_slashes) else {
            return true;
        };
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
        !self
            .admit_paths
            .iter()
            .any(|admit| path_under(&relative, admit))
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
            if let Ok(relative) = path.strip_prefix(workspace_root) {
                let key = crate::analysis::workspace::classify::normalize_path(relative);
                if !key.is_empty() {
                    out.insert(key);
                }
            }
        }
    }
    out
}

/// Find package manifests while skipping gitignored and nested-git trees so
/// a large ignored worktree cannot dominate manifest enumeration.
fn discover_manifest_dirs(workspace_root: &Path, ignored_directories: &[String]) -> Vec<PathBuf> {
    let mut found = BTreeSet::new();
    let mut stack = vec![workspace_root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if is_nested_git_repository(workspace_root, &dir) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if DEFAULT_IGNORED_DIRS.contains(&name) {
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
                    || is_nested_git_repository(workspace_root, &path)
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
