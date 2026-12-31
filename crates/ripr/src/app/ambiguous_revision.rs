//! A revision name that is both a branch and a tag (#21186).
//!
//! Git reads such a name as the tag and only warns on stderr, which ripr does
//! not show. A review of `--base release` can then compare with a tag that
//! already holds the change, find an empty diff and read as a clean result.
//! ripr keeps Git's choice and says which commit it used.

use std::path::Path;
use std::time::Duration;

/// First words of the warning. The gate finds it in saved guidance by them.
const AMBIGUOUS_REVISION_NAME: &str = "ambiguous_revision_name";

/// One local `for-each-ref`; a slower answer only loses the warning.
const PROBE_DEADLINE: Duration = Duration::from_secs(10);

/// Whether a guidance warning is the one [`ambiguous_name_warning`] writes.
pub(crate) fn is_ambiguous_name_warning(message: &str) -> bool {
    message
        .strip_prefix(AMBIGUOUS_REVISION_NAME)
        .is_some_and(|rest| rest.starts_with(':'))
}

/// The warning for `flag`'s `revision` when its name is a tag and a branch at
/// different commits. `None` when it is not, or when Git gives no answer: the
/// revision itself is resolved and refused elsewhere.
/// `budget` is the time the whole run has.
pub(crate) fn ambiguous_name_warning(
    root: &Path,
    flag: &str,
    revision: &str,
    budget: Duration,
) -> Option<String> {
    let name = ref_name(revision)?;
    let tag = format!("refs/tags/{name}");
    let branch = format!("refs/heads/{name}");
    let output = crate::git::run_git_output_with_deadline(
        root,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname) %(*objectname)",
            &tag,
            &branch,
        ],
        Some(budget.min(PROBE_DEADLINE)),
    )
    .ok()
    .filter(|output| output.status.success())?;
    let listing = String::from_utf8(output.stdout).ok()?;
    let tag_commit = commit_of(&listing, &tag)?;
    let branch_commit = commit_of(&listing, &branch)?;
    (tag_commit != branch_commit).then(|| {
        format!(
            "{AMBIGUOUS_REVISION_NAME}: `{name}` in `{flag} {revision}` is both a tag and a branch, \
             and Git reads it as the tag ({}), not the branch ({}). Pass `{branch}` for the \
             branch, or `{tag}` for the tag",
            short(tag_commit),
            short(branch_commit)
        )
    })
}

/// The name a revision starts with, without `~1`, `^{commit}` or `@{1}`.
/// `None` for a full ref, `HEAD` and text that is not a ref name.
fn ref_name(revision: &str) -> Option<&str> {
    let end = revision
        .find(['~', '^', ':'])
        .into_iter()
        .chain(revision.find("@{"))
        .min()
        .unwrap_or(revision.len());
    let name = &revision[..end];
    let is_name = !name.is_empty()
        && name != "HEAD"
        && !name.starts_with("refs/")
        && !name.starts_with('-')
        && !name.contains(['*', '?', '[', '\\', ' ']);
    is_name.then_some(name)
}

/// The commit `refname` holds in a listing, peeled for an annotated tag.
fn commit_of<'a>(listing: &'a str, refname: &str) -> Option<&'a str> {
    listing.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        if words.next() != Some(refname) {
            return None;
        }
        let object = words.next()?;
        Some(words.next().unwrap_or(object))
    })
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

#[cfg(test)]
mod tests;
