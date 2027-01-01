//! #21255: the changed files of a whole diff, those that a run sets aside
//! included. `--path`, `--exclude` and a `.gitattributes` mark say which
//! findings the operator wants; they do not make another file unchanged, and a
//! rule that asks what the code was before the diff must know every edit.

use super::copy_section::expand_copy_destinations;
use super::model::ChangedFile;
use super::parse::parse_unified_diff_bounded_scoped_core;
use super::path::{native_path_from_git_token, relative_paths_in_diff_git_header};
use std::path::{Path, PathBuf};

pub(crate) fn path_is_rust_source(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "rs")
}

/// Whether a deleted or binary section may hide Rust source the before-diff
/// readings need (#22414). A deleted document or image does not; a deleted or
/// binary `.rs` file may have held the type or trait they read.
pub(crate) fn rust_source_hidden_by_deleted_or_binary(
    deleted_paths: &[PathBuf],
    binary_paths: &[PathBuf],
    diff_text: &str,
) -> bool {
    deleted_paths.iter().any(|path| path_is_rust_source(path))
        || binary_paths.iter().any(|path| path_is_rust_source(path))
        || binary_diff_section_hides_rust_source(diff_text)
}

fn relative_path_from_git_side_token(token: &str) -> PathBuf {
    let path = native_path_from_git_token(token.trim());
    path.strip_prefix("a")
        .or_else(|_| path.strip_prefix("b"))
        .map(Path::to_path_buf)
        .unwrap_or(path)
}

fn paths_in_binary_sentinel(line: &str) -> Option<(PathBuf, PathBuf)> {
    let rest = line
        .trim_end_matches('\r')
        .strip_prefix("Binary files ")?
        .strip_suffix(" differ")?;
    let (left, right) = rest.rsplit_once(" and ")?;
    (!left.is_empty() && !right.is_empty()).then(|| {
        (
            relative_path_from_git_side_token(left),
            relative_path_from_git_side_token(right),
        )
    })
}

fn binary_diff_section_hides_rust_source(diff_text: &str) -> bool {
    let mut header = "";
    diff_text.lines().any(|line| {
        if line.starts_with("diff --git ") {
            header = line;
        }
        if line.trim_end() == "GIT binary patch" {
            return relative_paths_in_diff_git_header(header)
                .is_some_and(|(old, new)| path_is_rust_source(&old) || path_is_rust_source(&new));
        }
        if line.starts_with("Binary files ") && line.ends_with(" differ") {
            return paths_in_binary_sentinel(line)
                .is_some_and(|(old, new)| path_is_rust_source(&old) || path_is_rust_source(&new));
        }
        false
    })
}

/// Every changed file `diff_text` carries, or `None` when it may have changed
/// Rust code that this text does not show or the parser did not read. The names
/// of deleted files are not reported.
pub(crate) fn every_changed_file(diff_text: &str, root: &Path) -> Option<Vec<ChangedFile>> {
    let mut diff = parse_unified_diff_bounded_scoped_core(diff_text, |_| true).ok()?;
    let is_rust = path_is_rust_source;
    let unread = diff.truncated_file_sections > 0
        || diff.submodule_file_count > 0
        || diff.symlink_file_count > 0
        || has_a_rust_binary_patch(diff_text)
        || diff.binary_paths.iter().any(|path| is_rust(path))
        || diff.limitations.iter().any(|limitation| {
            let path = limitation.path.as_deref();
            path.is_none_or(|path| is_rust(Path::new(path)))
        });
    if unread {
        return None;
    }
    expand_copy_destinations(&mut diff.changed_files, &diff.copy_destination_paths, root).ok()?;
    Some(diff.changed_files)
}

/// Whether `git diff --binary` wrote a Rust file as a `GIT binary patch`, which
/// the parser passes over without a trace.
pub(crate) fn has_a_rust_binary_patch(diff_text: &str) -> bool {
    let mut header = "";
    diff_text.lines().any(|line| {
        if line.starts_with("diff --git ") {
            header = line;
        }
        line.trim_end() == "GIT binary patch"
            && relative_paths_in_diff_git_header(header)
                .is_some_and(|(old, new)| path_is_rust_source(&old) || path_is_rust_source(&new))
    })
}

#[cfg(test)]
mod tests;
