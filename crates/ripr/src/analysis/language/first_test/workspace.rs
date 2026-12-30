//! Workspace walk completeness for the first-test advice gate (#21966).

use crate::analysis::committed_source::read_dir_at;
use std::path::{Path, PathBuf};

fn skip_discovery_dir_name(name: &str) -> bool {
    matches!(name, ".git" | "node_modules" | "__pycache__")
}

#[cfg(feature = "lang-python")]
use super::super::adapter::LanguageAdapter;
#[cfg(feature = "lang-python")]
use super::super::python::{PythonAdapter, is_python_test_file};
/// Counters updated by the Python workspace walk.
#[cfg(feature = "lang-python")]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis::language) struct PythonWorkspaceWalkStats {
    pub skipped_links: usize,
    pub unlisted_entries: usize,
    pub pruned_may_hold_tests: bool,
}

#[cfg(feature = "lang-python")]
impl PythonWorkspaceWalkStats {
    pub(super) fn admits_no_tests_claim(&self) -> bool {
        self.skipped_links == 0 && self.unlisted_entries == 0 && !self.pruned_may_hold_tests
    }
}

#[cfg(feature = "lang-python")]
pub(in crate::analysis::language) fn note_python_pruned_directory(
    stats: &mut PythonWorkspaceWalkStats,
    dir: &Path,
) {
    if !stats.pruned_may_hold_tests && shallow_tree_may_hold_python_tests(dir) {
        stats.pruned_may_hold_tests = true;
    }
}

#[cfg(feature = "lang-python")]
pub(in crate::analysis::language) fn note_python_symlink(
    stats: &mut PythonWorkspaceWalkStats,
    path: &Path,
) {
    if python_symlink_may_hide_tests(path) {
        stats.skipped_links = stats.skipped_links.saturating_add(1);
    }
}

#[cfg(feature = "lang-python")]
fn python_symlink_may_hide_tests(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return true;
    };
    if metadata.is_dir() {
        return true;
    }
    if metadata.is_file() {
        let adapter = PythonAdapter;
        return adapter.accepts_path(path);
    }
    true
}

#[cfg(feature = "lang-python")]
fn shallow_tree_may_hold_python_tests(dir: &Path) -> bool {
    const MAX_DEPTH: usize = 4;
    let mut stack: Vec<(PathBuf, usize)> = vec![(dir.to_path_buf(), 0)];
    while let Some((current, depth)) = stack.pop() {
        let Ok(entries) = read_dir_at(&current) else {
            return true;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if is_python_test_file(&path) {
                return true;
            }
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            if skip_discovery_dir_name(name) {
                continue;
            }
            if depth + 1 < MAX_DEPTH
                && entry
                    .file_type()
                    .ok()
                    .is_some_and(|file_type| file_type.is_dir())
            {
                stack.push((path, depth + 1));
            }
        }
    }
    false
}

#[cfg(feature = "lang-typescript")]
pub(in crate::analysis::language) fn typescript_pruned_dirs_may_hold_tests(root: &Path) -> bool {
    use crate::analysis::language::is_test_file;
    use crate::config::is_typescript_dir_pruned_from_discovery;

    const MAX_DEPTH: usize = 4;
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = read_dir_at(&dir) else {
            return true;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            let Ok(file_type) = entry.file_type() else {
                return true;
            };
            if file_type.is_symlink() {
                continue;
            }
            if skip_discovery_dir_name(name) {
                continue;
            }
            if file_type.is_dir() {
                if is_typescript_dir_pruned_from_discovery(name) {
                    if shallow_tree_may_hold_typescript_tests(&path) {
                        return true;
                    }
                    continue;
                }
                if depth + 1 < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if is_test_file(&path)
                && path.strip_prefix(root).is_ok_and(|relative| {
                    crate::config::is_detectable_excluded_typescript_path(relative)
                })
            {
                return true;
            }
        }
    }
    false
}

#[cfg(feature = "lang-typescript")]
fn shallow_tree_may_hold_typescript_tests(dir: &Path) -> bool {
    use crate::analysis::language::is_test_file;

    const MAX_DEPTH: usize = 4;
    let mut stack: Vec<(PathBuf, usize)> = vec![(dir.to_path_buf(), 0)];
    while let Some((current, depth)) = stack.pop() {
        let Ok(entries) = read_dir_at(&current) else {
            return true;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if is_test_file(&path) {
                return true;
            }
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            if skip_discovery_dir_name(name) {
                continue;
            }
            if depth + 1 < MAX_DEPTH
                && entry
                    .file_type()
                    .ok()
                    .is_some_and(|file_type| file_type.is_dir())
            {
                stack.push((path, depth + 1));
            }
        }
    }
    false
}
