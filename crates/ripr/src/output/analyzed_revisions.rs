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

/// Whether untracked files are left out of what this run claims to cover: a
/// working-tree read, or a committed-history run with unanalyzed edits.
pub(crate) fn untracked_is_relevant(output: &crate::app::CheckOutput) -> bool {
    output.unanalyzed_working_tree || is_working_tree_read(output)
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

/// What the editor says about one open untracked file (#20388): the fact is
/// the one [`working_tree_untracked_message`] states, for a single file, with
/// its own staging command. Tests in the file can still count as evidence for
/// changes in tracked files, so the sentence does not say ripr ignored it.
pub(crate) fn open_untracked_file_message(path: &str) -> String {
    format!(
        "this file is untracked by Git, so its own lines are not in the working-tree diff, which \
         covers tracked files only, and their behavior was not analyzed. Tests in it can still \
         count as evidence for changes in tracked files. {}",
        open_untracked_file_recovery(path)
    )
}

/// The staging step for one open untracked file. A name a shell would split
/// or expand is single-quoted, and the code span cannot be closed by a
/// backtick in the name: a file name is repository text.
pub(crate) fn open_untracked_file_recovery(path: &str) -> String {
    let shown = crate::terminal_text::terminal_safe_inline(path.to_string());
    let plain = shown
        .chars()
        .all(|ch| ch.is_alphanumeric() || matches!(ch, '/' | '.' | '_' | '-'));
    let argument = if plain {
        shown
    } else {
        format!("'{}'", shown.replace('\'', "'\\''"))
    };
    let command = super::markdown::code_span(&format!("git add -N -- {argument}"));
    format!("Run {command} (intent-to-add) in the analyzed folder, then run ripr.refresh.")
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
