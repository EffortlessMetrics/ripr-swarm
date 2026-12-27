//! Whether a root is simply outside any Git repository (#17728).
//!
//! A repair start needs a committed base. For a root that is a plain
//! directory (a copied example, an extracted archive) the preflight behind
//! the start cannot be read, and "inspect the current workspace and rerun
//! `ripr check`" is advice a rerun can never satisfy. This probe lets the
//! refusal name the missing repository instead.
//!
//! Only Git's own "not a git repository" answer counts. A damaged or
//! half-present repository (an invalid gitfile, a missing gitdir target) is
//! a different state with its own repair, and a Git that cannot run
//! establishes nothing, so both read as `false`.

use std::path::{Path, PathBuf};
use std::time::Duration;

fn git_marker_present_at(ancestor: &Path) -> bool {
    // A dangling `.git` symlink is still a present (damaged) marker (#22108).
    ancestor.join(".git").symlink_metadata().is_ok()
}

/// Whether a `.git` file or directory exists on `root` or an ancestor.
///
/// Git can answer "not a git repository" when that marker is present but
/// unreadable (for example a corrupt `HEAD`), which is not the same as
/// having no repository at all (#22108).
fn root_for_enclosing_marker_walk(root: &Path) -> PathBuf {
    let joined = if root.is_absolute() {
        root.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(root)
    } else {
        root.to_path_buf()
    };
    if let Ok(canonical) = joined.canonicalize() {
        canonical
    } else {
        joined
    }
}

pub(crate) fn enclosing_git_marker_present(root: &Path) -> bool {
    root_for_enclosing_marker_walk(root)
        .ancestors()
        .any(git_marker_present_at)
}

/// `true` only when Git ran in `root` and reported no repository there.
pub(crate) fn root_is_outside_git(root: &Path, git_timeout: Option<Duration>) -> bool {
    if super::missing_gitdir_target_message(root).is_some() {
        return false;
    }
    let Ok(output) =
        crate::git::run_git_output_with_deadline(root, &["rev-parse", "--git-dir"], git_timeout)
    else {
        return false;
    };
    answer_means_outside_git(output.status.code(), &output.stderr)
        && !enclosing_git_marker_present(root)
}

/// Git exits 128 with `fatal: not a git repository (or any ...` when its
/// own discovery finds no repository enclosing the directory. An explicit
/// selector that names a missing repository (`GIT_DIR`) answers
/// `fatal: not a git repository: '<path>'` instead; that says nothing about
/// the root, and `git init` would not help, so it does not count.
fn answer_means_outside_git(code: Option<i32>, stderr: &[u8]) -> bool {
    code == Some(128)
        && super::git_reason_line(stderr)
            .is_some_and(|reason| reason.starts_with("fatal: not a git repository (or any"))
}

#[cfg(test)]
mod tests;
