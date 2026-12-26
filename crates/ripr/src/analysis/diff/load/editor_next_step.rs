//! The editor's next step after an analysis that could not start (#21109).
//!
//! `ripr check` prints its whole message, remedies included. An editor shows a
//! bounded one, so a remedy at the end is cut off, and a client that writes
//! its own advice does not know the repository: it named `main` to a
//! repository that has none. This reads the Git facts and names one step that
//! can work here, or none.

use std::path::Path;
use std::time::Duration;

use super::{HeadRefState, probe_head_ref_state, resolve_default_base, root_is_outside_git};

/// The step for a root outside Git. A damaged or refused repository has its
/// own repair in the failure message, so it gets no step here.
pub(crate) fn editor_next_step_outside_git(
    root: &Path,
    git_timeout: Option<Duration>,
) -> Option<String> {
    // Git also answers "not a git repository" when `.git` is there but damaged
    // (an empty `HEAD`), and `git init` does not repair that.
    let has_git_entry = std::path::absolute(root)
        .is_ok_and(|root| root.ancestors().any(|dir| dir.join(".git").exists()));
    (!has_git_entry && root_is_outside_git(root, git_timeout)).then(|| {
        "Open a folder that is inside a Git repository, or run `git init` here and commit once."
            .to_string()
    })
}

/// The step for a base that names no commit. `requested` is the base the
/// editor asked for; `None` means the default base was searched.
///
/// `HEAD` is offered only when it resolves: compared with the saved files, it
/// answers for uncommitted edits in every repository that has a commit.
pub(crate) fn editor_next_step_for_unresolved_base(
    root: &Path,
    requested: Option<&str>,
    git_timeout: Option<Duration>,
) -> Option<String> {
    match probe_head_ref_state(root, git_timeout) {
        // `git checkout --orphan` leaves HEAD without a commit in a
        // repository that has some: committing does not make a wrong base
        // resolve, and HEAD is no base yet.
        HeadRefState::Unborn if has_a_commit(root, git_timeout) => {
            return Some(
                "Set `ripr.baseRef` to a branch this repository has; the checked-out branch has no commits yet."
                    .to_string(),
            );
        }
        HeadRefState::Unborn => {
            return Some(
                "Commit once: this repository has no commits yet, so there is nothing to compare with."
                    .to_string(),
            );
        }
        HeadRefState::Unreadable(_) | HeadRefState::Unknown => return None,
        HeadRefState::Resolved => {}
    }
    if requested.is_some() {
        if let Ok(default_base) = resolve_default_base(root, git_timeout) {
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

/// True when any ref names a commit.
fn has_a_commit(root: &Path, git_timeout: Option<Duration>) -> bool {
    crate::git::run_git_output_with_deadline(
        root,
        &["rev-list", "--all", "--max-count=1"],
        git_timeout,
    )
    .is_ok_and(|output| output.status.success() && !output.stdout.is_empty())
}

#[cfg(test)]
mod tests;
