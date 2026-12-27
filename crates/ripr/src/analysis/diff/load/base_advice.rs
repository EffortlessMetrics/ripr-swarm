//! #15484: advice for an unresolved base that a branch fetch cannot supply
//! (a commit id or a version tag), and the spelling of a remote-tracking ref
//! the advice quotes.

use std::path::Path;
use std::time::Duration;

/// The shape of a missing ref that no branch fetch brings in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NonBranchRef {
    /// 7 to 64 hex digits. `full` when it has the length of a whole SHA-1
    /// (40) or SHA-256 (64) object id, which a server can be asked for.
    CommitId { full: bool },
    /// `v` followed by a digit, the common release-tag spelling.
    VersionTag,
}

/// Classifies a missing ref by spelling alone. Only these narrow shapes are
/// matched, and each allows only characters that are safe to quote inside
/// a suggested command; every other name keeps the branch advice.
pub(super) fn non_branch_kind(missing_ref: &str) -> Option<NonBranchRef> {
    let len = missing_ref.len();
    if (7..=64).contains(&len) && missing_ref.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Some(NonBranchRef::CommitId {
            full: len == 40 || len == 64,
        });
    }
    let mut chars = missing_ref.chars();
    let tag_like = chars.next() == Some('v')
        && chars.next().is_some_and(|cell| cell.is_ascii_digit())
        && missing_ref
            .chars()
            .all(|cell| cell.is_ascii_alphanumeric() || matches!(cell, '.' | '-' | '_' | '+'))
        && !missing_ref.contains("..")
        && !missing_ref.ends_with('.');
    tag_like.then_some(NonBranchRef::VersionTag)
}

/// The remote a suggested fetch names: the only plain remote, else `origin`
/// when configured. `None` when no remote is configured. An unknown remote
/// list, or several remotes without `origin`, names no remote.
pub(super) enum FetchRemote<'a> {
    Named(&'a str),
    Unnamed,
    NoneConfigured,
}

pub(super) fn fetch_remote(remotes: Option<&[String]>) -> FetchRemote<'_> {
    match remotes {
        Some([]) => FetchRemote::NoneConfigured,
        Some([only]) if super::remote_name_is_plain(only) => FetchRemote::Named(only),
        Some(list) if list.iter().any(|remote| remote == "origin") => FetchRemote::Named("origin"),
        _ => FetchRemote::Unnamed,
    }
}

/// The repair sentence for a missing commit id or version tag. It ends
/// without a full stop so the caller can append its own alternative.
pub(super) fn non_branch_advice(
    missing_ref: &str,
    kind: NonBranchRef,
    remote: FetchRemote<'_>,
    shallow: bool,
) -> String {
    let remote = match remote {
        FetchRemote::NoneConfigured => {
            return match kind {
                NonBranchRef::CommitId { .. } => format!(
                    "`{missing_ref}` looks like a commit id, and no git remote is configured, so \
                     no fetch can supply it: check the id with `git log --oneline --all`"
                ),
                NonBranchRef::VersionTag => format!(
                    "`{missing_ref}` looks like a tag, and no git remote is configured, so no \
                     fetch can supply it: `git tag --list` shows this repository's tags"
                ),
            };
        }
        FetchRemote::Named(name) => format!(" {name}"),
        FetchRemote::Unnamed => " <remote>".to_string(),
    };
    match kind {
        NonBranchRef::CommitId { full: true } if shallow => format!(
            "`{missing_ref}` is a commit id and this is a shallow clone: fetch the full history \
             with `git fetch --unshallow{remote}`, and if that does not bring the commit in, \
             fetch it by id as well with `git fetch{remote} {missing_ref}`"
        ),
        NonBranchRef::CommitId { full: true } => format!(
            "`{missing_ref}` is a commit id, which a branch fetch does not bring in: fetch it by \
             id with `git fetch{remote} {missing_ref}`"
        ),
        NonBranchRef::CommitId { full: false } if shallow => format!(
            "`{missing_ref}` looks like an abbreviated commit id and this is a shallow clone: \
             fetch the full history with `git fetch --unshallow{remote}`, and if that does not \
             bring the commit in, fetch it by its full id as well with `git fetch{remote} \
             <full commit id>`"
        ),
        NonBranchRef::CommitId { full: false } => format!(
            "`{missing_ref}` looks like an abbreviated commit id, which a branch fetch does not \
             bring in and Git fetches only by its full id: run `git fetch{remote} <full commit \
             id>`"
        ),
        NonBranchRef::VersionTag => format!(
            "`{missing_ref}` looks like a tag, which a branch fetch does not bring in: fetch tags \
             with `git fetch --tags{remote}`"
        ),
    }
}

/// The repair for a missing commit id or version tag, probing the repo's
/// remotes and depth. `None` for every other spelling. A branch that merely
/// looks like a tag or an id (`v2`, `deadbeef`) and already exists as a
/// fetched remote-tracking ref keeps that followable advice.
pub(super) fn non_branch_ref_repair(
    root: &Path,
    missing_ref: &str,
    flag: &str,
    git_timeout: Option<Duration>,
) -> Option<String> {
    let kind = non_branch_kind(missing_ref)?;
    let remotes = super::configured_remotes(root, git_timeout);
    if let Some(advice) =
        super::remote_tracking_advice(root, missing_ref, flag, remotes.as_deref(), git_timeout)
    {
        return Some(advice);
    }
    let shallow = super::is_shallow_repository(root, git_timeout);
    Some(non_branch_advice(
        missing_ref,
        kind,
        fetch_remote(remotes.as_deref()),
        shallow,
    ))
}

/// The spelling to quote for a resolvable `refs/remotes/<remote>/<ref>`:
/// the short `<remote>/<ref>` when Git resolves that short name to exactly
/// this ref, the full ref otherwise (a tag or local branch of the short name
/// shadows it, or the probe cannot answer).
pub(super) fn tracking_ref_spelling(
    root: &Path,
    full: &str,
    git_timeout: Option<Duration>,
) -> String {
    let Some(short) = full.strip_prefix("refs/remotes/") else {
        return full.to_string();
    };
    let resolves_to_full = crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "--symbolic-full-name", short],
        git_timeout,
    )
    .ok()
    .filter(|output| output.status.success())
    .is_some_and(|output| String::from_utf8_lossy(&output.stdout).trim() == full);
    if resolves_to_full {
        short.to_string()
    } else {
        full.to_string()
    }
}

/// `git ` for the current directory, or `git -C <root> ` when the selected
/// root is elsewhere, so a printed command acts on the analyzed repository.
pub(super) fn git_in_root_prefix(root: &Path) -> String {
    if root == Path::new(".") {
        "git ".to_string()
    } else {
        format!(
            "git -C {} ",
            crate::agent::loop_commands::shell_arg(
                &crate::agent::loop_commands::root_path_display(root)
            )
        )
    }
}

/// Upper bound on refs read for a did-you-mean, so a repository with a huge
/// ref namespace cannot make a diagnostic expensive.
const NEAR_MISS_REF_LIMIT: usize = 5000;

/// The shape of a missing base a typo explains better than a shallow clone:
/// a plain ref name (no revision syntax, no explicit `refs/` path). Commit
/// ids and version tags are answered earlier by [`non_branch_ref_repair`].
pub(super) fn is_plain_ref_name(missing_ref: &str) -> bool {
    !missing_ref.is_empty()
        && !missing_ref.starts_with('-')
        && !missing_ref.starts_with("refs/")
        && missing_ref
            .chars()
            .all(|cell| cell.is_ascii_alphanumeric() || matches!(cell, '_' | '.' | '-' | '/'))
}

/// Whether `name` is a local branch, tag or remote-tracking ref here.
/// Checked against ref paths, not `rev-parse`, so a short hex prefix of
/// some tree or blob object does not count as an existing ref.
pub(super) fn names_a_ref(root: &Path, name: &str, git_timeout: Option<Duration>) -> bool {
    ["refs/heads", "refs/tags", "refs/remotes"]
        .iter()
        .any(|space| {
            let full = format!("{space}/{name}");
            crate::git::run_git_output_with_deadline(
                root,
                &["show-ref", "--verify", "--quiet", &full],
                git_timeout,
            )
            .is_ok_and(|output| output.status.success())
        })
}

/// The closest local branch, remote-tracking branch or tag name to
/// `missing_ref`, by the shared did-you-mean distance. A local probe, no
/// network. `None` when nothing is close or Git cannot answer. Only names
/// that are safe to quote are candidates.
pub(super) fn near_miss_ref(
    root: &Path,
    missing_ref: &str,
    git_timeout: Option<Duration>,
) -> Option<String> {
    let count = format!("--count={NEAR_MISS_REF_LIMIT}");
    let output = crate::git::run_git_output_with_deadline(
        root,
        &[
            "for-each-ref",
            &count,
            "--format=%(refname) %(objecttype) %(*objecttype)",
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ],
        git_timeout,
    )
    .ok()
    .filter(|output| output.status.success())?;
    let text = String::from_utf8_lossy(&output.stdout);
    let names: Vec<&str> = text
        .lines()
        .filter_map(|line| {
            // Only a ref that peels to a commit can be a working base: a
            // tag on a tree or blob is never offered as the correction.
            let mut fields = line.split(' ');
            let full = fields.next()?;
            let peels_to_commit = fields.any(|kind| kind == "commit");
            if !peels_to_commit {
                return None;
            }
            full.strip_prefix("refs/heads/")
                .or_else(|| full.strip_prefix("refs/tags/"))
                .or_else(|| full.strip_prefix("refs/remotes/"))
        })
        // A ref that exists but does not peel to a commit (a tag on a
        // tree) must not be offered as its own correction.
        .filter(|name| is_plain_ref_name(name) && !name.ends_with("/HEAD") && *name != missing_ref)
        .collect();
    crate::config::did_you_mean(missing_ref, &names).map(str::to_string)
}

/// The conventional other name of a default branch (`main` for `master`
/// and back) when this repository has it as a local branch that names a
/// commit. Edit distance alone never links the two names.
pub(super) fn default_branch_counterpart(
    root: &Path,
    missing_ref: &str,
    git_timeout: Option<Duration>,
) -> Option<String> {
    let counterpart = match missing_ref {
        "main" => "master",
        "master" => "main",
        _ => return None,
    };
    super::git_ref_output(
        root,
        &format!("refs/heads/{counterpart}^{{commit}}"),
        git_timeout,
    )
    .filter(|output| output.status.success())
    .map(|_| counterpart.to_string())
}

#[cfg(test)]
mod tests;
