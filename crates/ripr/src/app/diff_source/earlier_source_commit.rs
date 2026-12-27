//! What to check instead when the last commit held nothing to check.
//!
//! On a clean checkout of the default branch a bare `ripr check` reads the
//! last commit (#13644). In many repositories that commit is a merge of docs,
//! a dependency bump or a release, so a first run says "nothing to check" and
//! names no range that would show anything (#20297). This names the newest
//! earlier commit that changed production source, as a `--base` to copy.

use crate::domain::LanguageId;
use std::path::Path;
use std::time::Duration;

/// How many first-parent commits are looked at, the last commit included.
const SEARCHED_COMMITS: usize = 50;

/// An earlier commit worth checking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EarlierSourceCommit {
    /// The commit's abbreviated hash.
    pub(crate) commit: String,
    /// Its first parent, spelled from `HEAD`: `HEAD~3`.
    pub(crate) base: String,
}

/// The newest commit before `HEAD` that changed a production file of an
/// `enabled` language under `root`. `None` when there is none among the last
/// [`SEARCHED_COMMITS`], or Git cannot say.
pub(crate) fn earlier_source_commit(
    root: &Path,
    enabled: &[LanguageId],
    git_timeout: Option<Duration>,
) -> Option<EarlierSourceCommit> {
    let count = SEARCHED_COMMITS.to_string();
    let output = crate::git::run_git_output_with_deadline(
        root,
        &[
            "log",
            "--first-parent",
            // A merge is compared with its first parent, like `HEAD~N` is.
            "-m",
            "--no-show-signature",
            "--no-renames",
            "--no-ext-diff",
            "--relative",
            "--name-status",
            "-z",
            "--format=%x01%h %p%x00",
            "-n",
            &count,
            "HEAD",
        ],
        Some(git_timeout.unwrap_or(Duration::from_secs(5))),
    )
    .ok()
    .filter(|output| output.status.success())?;
    newest_in_log(&String::from_utf8_lossy(&output.stdout), enabled)
}

fn newest_in_log(log: &str, enabled: &[LanguageId]) -> Option<EarlierSourceCommit> {
    log.split('\u{1}')
        .skip(1)
        .enumerate()
        // The last commit is the one that had nothing to check.
        .skip(1)
        .find_map(|(distance, entry)| {
            let mut fields = entry.split('\0').map(|field| field.trim_matches('\n'));
            let (commit, parents) = fields.next()?.split_once(' ')?;
            // Without a parent (a root commit, a shallow clone's oldest
            // commit) there is no base to name.
            if parents.is_empty() {
                return None;
            }
            let mut fields = fields.filter(|field| !field.is_empty());
            while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
                if status != "D" && is_production_source(Path::new(path), enabled) {
                    return Some(EarlierSourceCommit {
                        commit: commit.to_string(),
                        base: format!("HEAD~{}", distance + 1),
                    });
                }
            }
            None
        })
}

/// A source file of an enabled language whose path does not say it is a test.
fn is_production_source(path: &Path, enabled: &[LanguageId]) -> bool {
    crate::analysis::language::route(path).is_some_and(|language| enabled.contains(&language))
        && !path_says_test(path)
}

fn path_says_test(path: &Path) -> bool {
    let in_test_directory = path.parent().is_some_and(|parent| {
        parent.components().any(|component| {
            matches!(
                component.as_os_str().to_str(),
                Some("test" | "tests" | "__tests__" | "spec" | "benches" | "examples")
            )
        })
    });
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    in_test_directory
        || matches!(stem, "test" | "tests" | "conftest")
        || stem.starts_with("test_")
        || [".test", ".spec", "_test", "_tests"]
            .iter()
            .any(|suffix| stem.ends_with(suffix))
}

#[cfg(test)]
mod tests;
