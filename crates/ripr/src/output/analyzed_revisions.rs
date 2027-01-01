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

/// How a working-tree read used the untracked files it lists (#20437). The
/// read walks test files on disk, so a test in a file Git does not hold can
/// count toward a result, while a committed read never sees it. Saying such
/// a file was "not analyzed" beside a result its test decided would be
/// untrue, so each surface names it apart.
pub(crate) struct UntrackedReading {
    /// Files a kept related test with a path to the change came from, in the
    /// order of the untracked list.
    pub(crate) read: Vec<String>,
    /// The other untracked files.
    pub(crate) rest: Vec<String>,
    /// A finding kept fewer related tests than it matched, so a file in
    /// `rest` may still hold a test that counts. No surface may then say
    /// that those files were not read.
    pub(crate) rest_may_hold_tests: bool,
}

/// Sort `untracked` by what `findings` show of it. A related row with no
/// established path to the change (`no_call_path`) is an examined test that
/// decided nothing, so its file is not called read.
pub(crate) fn untracked_reading(
    findings: &[crate::domain::Finding],
    untracked: &[String],
) -> UntrackedReading {
    // A backslash separates directories only on Windows; elsewhere it is a
    // file-name character, and folding it would match another file.
    let stable = |path: &str| {
        let path = if cfg!(windows) {
            path.replace('\\', "/")
        } else {
            path.to_string()
        };
        path.trim_start_matches("./").to_string()
    };
    let related = findings
        .iter()
        .flat_map(|finding| finding.related_tests.iter())
        .filter(|test| test.miss != Some(crate::domain::RelatedTestMiss::NoCallPath))
        .map(|test| stable(&test.file.to_string_lossy()))
        .collect::<std::collections::BTreeSet<_>>();
    let (read, rest): (Vec<String>, Vec<String>) = untracked
        .iter()
        .cloned()
        .partition(|path| related.contains(&stable(path)));
    let rest_may_hold_tests = !rest.is_empty()
        && findings
            .iter()
            .any(|finding| finding.related_tests_total() > finding.related_tests.len());
    UntrackedReading {
        read,
        rest,
        rest_may_hold_tests,
    }
}

/// What every surface says of the tests in a read file. A kept row does
/// not record whether it decided the class (an absent miss is not credit),
/// so "count" would claim more than the row shows.
pub(crate) const UNTRACKED_READ_VERB: &str = "may count toward";

/// The clause a surface adds about `rest` when the kept related tests are
/// not all of them.
pub(crate) const UNTRACKED_MAY_HOLD_TESTS: &str =
    "a test there may still count toward these results, because not every related test is kept";

/// What to say about untracked files whose tests may count toward the results
/// (#20437): the tests were read, Git does not hold them, and the step that
/// keeps the result after a commit. `None` when there is no such file.
pub(crate) fn untracked_tests_read_message(
    reading: &UntrackedReading,
    display: impl Fn(&str) -> String,
) -> Option<String> {
    if reading.read.is_empty() {
        return None;
    }
    let listing = name_paths(&reading.read, display);
    let verb = UNTRACKED_READ_VERB;
    Some(format!(
        "Tests in untracked files ({listing}) were read and {verb} these results, but Git \
         does not hold them: run `git add <path>` before you commit, or a committed read will \
         not see them."
    ))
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
