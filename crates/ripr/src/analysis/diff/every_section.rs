//! #21255: the changed files of a whole diff, those that a run sets aside
//! included. `--path`, `--exclude` and a `.gitattributes` mark say which
//! findings the operator wants; they do not make another file unchanged, and a
//! rule that asks what the code was before the diff must know every edit.

use super::copy_section::expand_copy_destinations;
use super::model::ChangedFile;
use super::parse::parse_unified_diff_bounded_scoped_core;
use std::path::Path;

/// Every changed file `diff_text` carries, or `None` when it may have changed
/// Rust code that this text does not show or the parser did not read. The names
/// of deleted files are not reported.
pub(crate) fn every_changed_file(diff_text: &str, root: &Path) -> Option<Vec<ChangedFile>> {
    let mut diff = parse_unified_diff_bounded_scoped_core(diff_text, |_| true).ok()?;
    let is_rust = |path: &Path| path.extension().is_some_and(|extension| extension == "rs");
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
        line.trim_end() == "GIT binary patch" && header.contains(".rs")
    })
}

#[cfg(test)]
mod tests;
