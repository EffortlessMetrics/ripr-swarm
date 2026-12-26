//! Shared base/head labels for diff-scoped check headers.
//!
//! Every diff-scoped check format names the base and head it analyzed, so a
//! reader can tell a committed-history run (`HEAD <sha>`) from a working-tree
//! run (`working tree (HEAD <sha> plus any uncommitted changes)`) without
//! re-deriving it from flags. Human and GitHub text use these labels; JSON and
//! SARIF carry the same facts as fields ([`head_source`], full commits).

use crate::analysis::AnalyzedRevisions;

/// Length of the abbreviated commit ids in text headers.
const SHORT_COMMIT_LEN: usize = 7;

fn short(commit: &str) -> &str {
    commit.get(..SHORT_COMMIT_LEN).unwrap_or(commit)
}

/// `origin/main 1a2b3c4`, plus the merge base the diff started from when it
/// differs from the base tip, so a base that advanced after the branch forked
/// is not read as the diff origin.
pub(crate) fn base_label(revisions: &AnalyzedRevisions) -> String {
    let mut label = match revisions.base_commit.as_deref() {
        Some(commit) => format!("{} {}", revisions.base_ref, short(commit)),
        None => format!("{} (commit unresolved)", revisions.base_ref),
    };
    if let Some(merge_base) = revisions.merge_base_commit.as_deref() {
        label.push_str(&format!(" (diff from merge base {})", short(merge_base)));
    }
    label
}

/// `HEAD 5d6e7f8` for a committed-history run, or
/// `working tree (HEAD 5d6e7f8 plus any uncommitted changes)` for a working-tree
/// run.
pub(crate) fn head_label(revisions: &AnalyzedRevisions) -> String {
    match (revisions.head_commit.as_deref(), revisions.working_tree) {
        (Some(commit), false) => format!("HEAD {}", short(commit)),
        (Some(commit), true) => {
            format!(
                "working tree (HEAD {} plus any uncommitted changes)",
                short(commit)
            )
        }
        (None, false) => "HEAD (commit unresolved)".to_string(),
        (None, true) => {
            "working tree (HEAD commit unresolved, plus any uncommitted changes)".to_string()
        }
    }
}

/// Machine token for where the analyzed diff ended: `commit` or
/// `working_tree`.
pub(crate) fn head_source(revisions: &AnalyzedRevisions) -> &'static str {
    if revisions.working_tree {
        "working_tree"
    } else {
        "commit"
    }
}

/// `true` when the run's diff ended at the working tree (a default-selected
/// or `--worktree` read). Output notes use it to describe the working-tree
/// read (merge base to working tree) instead of a `<base>...HEAD` range.
pub(crate) fn is_working_tree_read(output: &crate::app::CheckOutput) -> bool {
    output
        .analyzed_revisions
        .as_ref()
        .is_some_and(|revisions| revisions.working_tree)
}

/// `true` when a committed-history run compared `HEAD` with a base that
/// already contains it: the merge base the diff started from is `HEAD`
/// itself while the base tip is another commit. The range is then empty by
/// construction (a branch that is behind its base, or already merged into
/// it), which is a different cause from "no file in a language ripr
/// analyzes". A working-tree read is excluded: its diff ends at the tree, not
/// at `HEAD`. Unresolved commits never establish it: an unknown base tip is
/// not evidence that the base is ahead (a base that is `HEAD` itself, whose
/// tip probe failed, also has `HEAD` as its merge base).
pub(crate) fn head_is_contained_in_base(revisions: &AnalyzedRevisions) -> bool {
    !revisions.working_tree
        && revisions.base_commit.is_some()
        && revisions.merge_base_commit.is_some()
        && revisions.merge_base_commit == revisions.head_commit
        && revisions.base_commit != revisions.head_commit
}

/// Names at most three paths, then `and N more`, after `display` escapes
/// each one for its surface.
pub(crate) fn name_paths(paths: &[String], display: impl Fn(&str) -> String) -> String {
    const NAMED_PATHS: usize = 3;
    let named = paths
        .iter()
        .take(NAMED_PATHS)
        .map(|path| display(path))
        .collect::<Vec<_>>();
    let more = paths.len().saturating_sub(NAMED_PATHS);
    if more > 0 {
        format!("{} and {more} more", named.join(", "))
    } else {
        named.join(", ")
    }
}

/// The untracked files that supplied a related test to a finding of this run
/// (#20437), in the order of `untracked`. A working-tree read walks test
/// files on disk, so a new test file counts before Git holds it, while a
/// committed read never sees it. Saying such a file was "not analyzed" beside
/// a result its test decided would be untrue, so each surface names it apart.
pub(crate) fn untracked_test_files_read(
    findings: &[crate::domain::Finding],
    untracked: &[String],
) -> Vec<String> {
    if untracked.is_empty() {
        return Vec::new();
    }
    let stable = |path: &str| path.replace('\\', "/").trim_start_matches("./").to_string();
    let related = findings
        .iter()
        .flat_map(|finding| finding.related_tests.iter())
        .map(|test| stable(&test.file.to_string_lossy()))
        .collect::<std::collections::BTreeSet<_>>();
    untracked
        .iter()
        .filter(|path| related.contains(&stable(path)))
        .cloned()
        .collect()
}

/// The untracked files no finding's related test came from.
pub(crate) fn untracked_files_not_read(untracked: &[String], read: &[String]) -> Vec<String> {
    untracked
        .iter()
        .filter(|path| !read.contains(path))
        .cloned()
        .collect()
}

/// What to say about untracked files whose tests count toward the results
/// (#20437): the tests were read, Git does not hold them, and the step that
/// keeps the result after a commit. `None` when there is no such file.
pub(crate) fn untracked_tests_read_message(
    paths: &[String],
    display: impl Fn(&str) -> String,
) -> Option<String> {
    if paths.is_empty() {
        return None;
    }
    let listing = name_paths(paths, display);
    Some(format!(
        "Tests in untracked files ({listing}) were read and count toward these results, but Git \
         does not hold them: run `git add <path>` before you commit, or a committed read will \
         not see them."
    ))
}

/// The disclosure for untracked routed source files on a working-tree read.
/// `git diff <merge-base>` covers tracked files only, so these files are not
/// in the analyzed diff; the remedy is intent-to-add or staging, never
/// `--worktree` (already in effect). `None` when no such file exists.
pub(crate) fn working_tree_untracked_message(
    paths: &[String],
    display: impl Fn(&str) -> String,
) -> Option<String> {
    working_tree_untracked_message_then(paths, display, "re-run `ripr check`")
}

/// [`working_tree_untracked_message`] with the surface's own last step: the
/// editor refreshes instead of re-running `ripr check` (#20388). The fact and
/// the staging remedy stay one sentence with one owner.
pub(crate) fn working_tree_untracked_message_then(
    paths: &[String],
    display: impl Fn(&str) -> String,
    then: &str,
) -> Option<String> {
    if paths.is_empty() {
        return None;
    }
    let listing = name_paths(paths, display);
    Some(format!(
        "Untracked files ({listing}) are not in the working-tree diff, which covers tracked \
         files only, so their behavior was not analyzed; run `git add -N <path>` (intent-to-add) \
         or stage them, then {then}."
    ))
}

/// The disclosure for gitignored routed source files on a working-tree read
/// (#7467). Like untracked files they are in neither diff, but plain
/// `git add -N` refuses ignored paths, so the remedy names the force
/// intent-to-add form. `None` when no such file exists.
pub(crate) fn working_tree_ignored_message(
    paths: &[String],
    display: impl Fn(&str) -> String,
) -> Option<String> {
    if paths.is_empty() {
        return None;
    }
    let listing = name_paths(paths, display);
    Some(format!(
        "Gitignored files ({listing}) are not in the working-tree diff, which covers tracked \
         files only, so their behavior was not analyzed; run `git add -f -N <path>` (force \
         intent-to-add) or stage them with `git add -f`, then re-run `ripr check`."
    ))
}

/// The disclosure for gitignored routed source files on a committed-history
/// read (#7467). The committed diff covers tracked files only, so these
/// files were read as absent, never as evidence; the remedy is the same
/// force intent-to-add form as the working-tree arm. `None` when no such
/// file exists.
pub(crate) fn committed_history_ignored_message(
    paths: &[String],
    display: impl Fn(&str) -> String,
) -> Option<String> {
    if paths.is_empty() {
        return None;
    }
    let listing = name_paths(paths, display);
    Some(format!(
        "Gitignored files ({listing}) are not in the committed-history diff, which covers \
         tracked files only, so their behavior was not analyzed; `git add -f <path>` and \
         commit them before re-running `ripr check --committed`, or run `git add -f -N <path>` \
         (force intent-to-add) and re-run `ripr check --worktree`."
    ))
}

#[cfg(test)]
mod tests;
