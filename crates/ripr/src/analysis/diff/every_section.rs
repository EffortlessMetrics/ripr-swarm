//! #21255: the changed files of a whole diff, those that a run sets aside
//! included. `--path`, `--exclude` and a `.gitattributes` mark say which
//! findings the operator wants; they do not make another file unchanged, and a
//! rule that asks what the code was before the diff must know every edit.

use super::copy_section::expand_copy_destinations;
use super::model::ChangedFile;
use super::parse::parse_unified_diff_bounded_scoped_core;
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
        || has_a_rust_binary_patch(diff_text)
}

/// Every changed file `diff_text` carries, or `None` when it may have changed
/// Rust code that this text does not show or the parser did not read. The names
/// of deleted files are not reported.
pub(crate) fn every_changed_file(diff_text: &str, root: &Path) -> Option<Vec<ChangedFile>> {
    let mut diff = parse_unified_diff_bounded_scoped_core(diff_text, |_| true).ok()?;
    let unread = diff.truncated_file_sections > 0
        || diff.submodule_file_count > 0
        || diff.symlink_file_count > 0
        || rust_source_hidden_by_deleted_or_binary(
            &diff.deleted_paths,
            &diff.binary_paths,
            diff_text,
        )
        || diff.limitations.iter().any(|limitation| {
            let path = limitation.path.as_deref();
            path.is_none_or(|path| path_is_rust_source(Path::new(path)))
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
        line.trim_end() == "GIT binary patch" && header.contains(".rs")
    })
}

#[cfg(test)]
mod tests;
