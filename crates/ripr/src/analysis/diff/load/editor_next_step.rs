//! The editor's next step after an analysis that could not start (#21109,
//! #22108).
//!
//! `ripr check` prints its whole message, remedies included. An editor shows a
//! bounded one, so a remedy at the end is cut off, and a client that writes
//! its own advice does not know the repository: it named `main` to a
//! repository that has none. This reads the Git facts and names one step that
//! can work here, or none.

use std::path::Path;
use std::time::Duration;

use super::{
    HeadRefState, default_base_probe, probe_head_ref_state, resolve_default_base,
    root_is_outside_git, worktree_diff_origin,
};

const OUTSIDE_GIT_STEP: &str =
    "Open a folder that is inside a Git repository, or run `git init` here and commit once.";
const UNBORN_COMMIT_ONCE_STEP: &str =
    "Commit once: this repository has no commits yet, so there is nothing to compare with.";
const UNBORN_HEAD_BASE_STEP: &str =
    "This repository has no commits yet: `git add` your files and set `ripr.baseRef` to `HEAD`.";

/// The step for a root outside Git. A damaged or refused repository has its
/// own repair in the failure message, so it gets no step here.
#[doc(hidden)]
pub fn editor_next_step_outside_git(root: &Path, git_timeout: Option<Duration>) -> Option<String> {
    root_is_outside_git(root, git_timeout).then(|| OUTSIDE_GIT_STEP.to_string())
}

/// The step for a base that names no commit. `requested` is the base the
/// editor asked for; `None` means the default base was searched.
///
/// `HEAD` answers for uncommitted edits in every repository, whatever its
/// branches are called. Before the first commit it compares the files that
/// `git add` named with an empty tree.
#[doc(hidden)]
pub fn editor_next_step_for_unresolved_base(
    root: &Path,
    requested: Option<&str>,
    git_timeout: Option<Duration>,
) -> Option<String> {
    match probe_head_ref_state(root, git_timeout) {
        HeadRefState::Unborn => {
            let step = if unborn_commit_once_is_the_only_remedy(root, requested, git_timeout) {
                UNBORN_COMMIT_ONCE_STEP
            } else {
                UNBORN_HEAD_BASE_STEP
            };
            return Some(step.to_string());
        }
        HeadRefState::Unreadable(_) | HeadRefState::Unknown => return None,
        HeadRefState::Resolved => {}
    }
    if requested.is_some() {
        // A default base without common history (a shallow clone) would only
        // fail in another way.
        if let Ok(default_base) = resolve_default_base(root, git_timeout)
            && worktree_diff_origin(root, &default_base, git_timeout).is_ok()
        {
            return Some(format!(
                "Clear `ripr.baseRef` to compare with `{}`, or set it to a ref this repository has.",
                crate::terminal_text::terminal_safe(default_base)
            ));
        }
    } else if matches!(crate::config::configured_base_ref(root), Ok(Some(_))) {
        return Some(
            "Set `analysis.base_ref` in ripr.toml to a ref this repository has, or remove it."
                .to_string(),
        );
    }
    Some(
        "Set `ripr.baseRef` to `HEAD` to check uncommitted edits, or to the branch you want to compare with."
            .to_string(),
    )
}

/// One instruction for an unborn repository: commit once only when the first
/// commit creates the default base and the editor did not ask for another ref.
fn unborn_commit_once_is_the_only_remedy(
    root: &Path,
    requested: Option<&str>,
    git_timeout: Option<Duration>,
) -> bool {
    requested.is_none()
        && matches!(crate::config::configured_base_ref(root), Ok(None))
        && first_commit_gives_a_base(root, git_timeout)
}

/// Whether the first commit creates the default base: the search takes a local
/// `main` or `master`, unless ripr.toml names another ref.
fn first_commit_gives_a_base(root: &Path, git_timeout: Option<Duration>) -> bool {
    matches!(
        default_base_probe(root, &["symbolic-ref", "--quiet", "HEAD"], git_timeout),
        Ok(Some(output)) if matches!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "refs/heads/main" | "refs/heads/master"
        )
    )
}

#[cfg(test)]
mod tests;
