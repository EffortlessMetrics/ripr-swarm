//! Whether PR guidance describes the commit checked out for this gate run.
//!
//! `gate evaluate` reads a guidance file some earlier step wrote. A leftover or
//! cached file from another commit is a complete, valid document, so without
//! this check it yields a green decision about code nobody is merging (#20359).

use std::path::Path;
use std::time::Duration;

/// Bound on each probe, so a wedged repository cannot hang the gate.
const CHECKOUT_PROBE_DEADLINE: Duration = Duration::from_secs(10);

/// The checkout's `HEAD` when guidance for `guidance_head` describes another
/// commit. `None` when it describes this one, and when that cannot be known:
/// no Git checkout, an inherited repository selector, or a recorded head that
/// is not a commit id.
pub(super) fn checkout_head_unlike(root: &Path, guidance_head: &str) -> Option<String> {
    if !is_commit_id(guidance_head) || crate::git::inherited_repository_selector().is_some() {
        return None;
    }
    let head = git_stdout(root, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])?;
    let head = head.trim();
    if head.is_empty() || head == guidance_head {
        return None;
    }
    // GitHub checks out a merge of the pull request into its base, while the
    // guidance may name the pull request's own head. That is the same change.
    // The parents come from the commit object because a shallow checkout
    // cannot resolve `HEAD^2`.
    let commit = git_stdout(root, &["cat-file", "commit", head])?;
    (!merges(&commit, guidance_head)).then(|| head.to_string())
}

/// True when the raw commit object is a merge that brought in `side`: any
/// parent but the first, which is the branch merged into.
fn merges(commit: &str, side: &str) -> bool {
    commit
        .lines()
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.strip_prefix("parent "))
        .skip(1)
        .any(|parent| parent == side)
}

fn is_commit_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn git_stdout(root: &Path, args: &[&str]) -> Option<String> {
    crate::git::run_git_output_with_deadline(root, args, Some(CHECKOUT_PROBE_DEADLINE))
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
}

#[cfg(test)]
mod tests;
