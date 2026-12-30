//! Workspace walk pruning: gitignored trees and nested Git checkouts (#20757).
//!
//! Discovery walks the disk without applying `.gitignore`, so ignored agent
//! worktrees and nested repositories could inflate the Rust file index and
//! trip `diff_scope_oversized`. One batched `git status` supplies ignored
//! directory prefixes; manifest-declared target paths stay reachable (#20226).

use super::DEFAULT_IGNORED_DIRS;
use crate::analysis::workspace::cargo_targets;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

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
    /// Reuse one loaded ruleset per workspace root for the whole process.
    pub(crate) fn shared(workspace_root: &Path) -> Arc<Self> {
        static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<WalkPrune>>>> = OnceLock::new();
        let workspace_root =
            std::path::absolute(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
        let mut guard = CACHE
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(prune) = guard.get(&workspace_root) {
            return Arc::clone(prune);
        }
        let prune = Arc::new(Self::load_uncached(&workspace_root));
        guard.insert(workspace_root, Arc::clone(&prune));
        prune
    }

    fn load_uncached(workspace_root: &Path) -> Self {
        let linked_package_roots = linked_package_directory_roots(workspace_root);
        let ignored_directories =
            crate::analysis::committed_source::git_ignored_directory_prefixes(workspace_root)
                .unwrap_or_default();
        let admit_paths = if ignored_directories.is_empty() {
            BTreeSet::new()
        } else {
            let manifest_dirs =
                discover_manifest_dirs(workspace_root, &ignored_directories, &linked_package_roots);
            explicit_admit_paths(workspace_root, &manifest_dirs)
        };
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

fn workspace_member_literal_paths(workspace_root: &Path) -> Vec<String> {
    let Ok(text) = crate::bounded_input::read_metadata_toml(workspace_root.join("Cargo.toml"))
    else {
        return Vec::new();
    };
    let Ok(value) = toml::from_str::<toml::Value>(&text) else {
        return Vec::new();
    };
    let Some(workspace) = value.get("workspace") else {
        return Vec::new();
    };
    let Some(members) = workspace
        .get("members")
        .and_then(|member| member.as_array())
    else {
        return Vec::new();
    };
    members
        .iter()
        .filter_map(|entry| entry.as_str())
        .filter(|member| !member.contains(['*', '?', '[']))
        .map(|member| normalize_slashes(member.trim()))
        .filter(|member| !member.is_empty())
        .collect()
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
    for member in workspace_member_literal_paths(workspace_root) {
        roots.insert(member.clone());
        let member_dir = workspace_root.join(&member);
        if member_dir.is_dir() {
            collect_path_dependency_roots_from_manifest(workspace_root, &member_dir, &mut roots);
        }
    }
    roots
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
