//! Finds what `ripr.toml` and `.gitattributes` kept out of a diff-scoped review
//! (#21216, #21941).

use crate::analysis::language::GeneratedRustSources;
use crate::analysis::{partition_linguist_marked, with_attributes_from_head};
use crate::config::{CONFIG_FILE_NAME, RiprConfig, enclosing_config_directories};
use crate::output::review_comments::{ReviewConfigScope, display_paths, normalize_path_text};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The diff that found the range already ran, so this path-limited query is
/// near-instant; the bound only stops a stalled Git.
const CONFIG_QUERY_TIMEOUT: Duration = Duration::from_secs(30);

/// Exclusions that keep changed paths out of diff-scoped review judgment.
pub(crate) struct DiffScopedReviewExclusions {
    pub(crate) scope: ReviewConfigScope,
    pub(crate) judgment_excluded_paths: BTreeSet<PathBuf>,
}

pub(crate) fn diff_scoped_review_exclusions(
    root: &Path,
    config: &RiprConfig,
    diff: &crate::analysis::ParsedDiff,
    base: &str,
    head: &str,
    from_head: bool,
    git_timeout: Option<Duration>,
) -> Result<DiffScopedReviewExclusions, String> {
    let materially_changed = materially_changed_paths(diff);
    let generated = GeneratedRustSources::for_repo(root, &config.languages().rust);
    let config_excluded = materially_changed
        .iter()
        .map(|file| &file.path)
        .filter(|path| generated.is_configured_pattern_exclusion(path))
        .cloned()
        .collect::<Vec<PathBuf>>();
    let linguist = with_attributes_from_head(from_head, move || {
        partition_linguist_marked(root, materially_changed, git_timeout)
    })?;
    let linguist_excluded = linguist
        .exclusions
        .iter()
        .map(|(path, _)| PathBuf::from(path))
        .collect::<Vec<PathBuf>>();
    let judgment_excluded_paths: BTreeSet<PathBuf> = config_excluded
        .iter()
        .cloned()
        .chain(linguist_excluded.iter().cloned())
        .collect();
    Ok(DiffScopedReviewExclusions {
        scope: ReviewConfigScope {
            excluded_files: display_paths(&config_excluded),
            gitattributes_excluded_files: display_paths(&linguist_excluded),
            changed_config_files: changed_config_files(root, diff, base, head),
        },
        judgment_excluded_paths,
    })
}

fn materially_changed_paths(
    diff: &crate::analysis::ParsedDiff,
) -> Vec<crate::analysis::ChangedFile> {
    diff.changed_files
        .iter()
        .filter(|file| !(file.added_lines.is_empty() && file.removed_lines.is_empty()))
        .filter(|file| !diff.deleted_paths.contains(&file.path))
        .cloned()
        .collect()
}

pub(crate) fn path_excluded_from_review_judgment(
    path: &Path,
    excluded: &BTreeSet<PathBuf>,
) -> bool {
    excluded.contains(path)
}

/// `ripr.toml` files the range changes among those discovery considers for
/// `root`, spelled relative to `root`.
fn changed_config_files(
    root: &Path,
    diff: &crate::analysis::ParsedDiff,
    base: &str,
    head: &str,
) -> Vec<String> {
    let own = Path::new(CONFIG_FILE_NAME);
    let mut changed = Vec::new();
    if diff
        .changed_files
        .iter()
        .map(|file| file.path.as_path())
        .chain(diff.deleted_paths.iter().map(PathBuf::as_path))
        .chain(diff.pure_rename_paths.iter().map(PathBuf::as_path))
        .chain(diff.copy_destination_paths.iter().map(PathBuf::as_path))
        .any(|path| path == own)
    {
        changed.push(CONFIG_FILE_NAME.to_string());
    }
    // The review diff stops at `root`, but the settings of a workspace member
    // usually live above it.
    let directories = enclosing_config_directories(root);
    for (index, directory) in directories.iter().enumerate() {
        if range_changes_file(directory, CONFIG_FILE_NAME, base, head) {
            let up = "../".repeat(index + 1);
            changed.push(normalize_path_text(Path::new(&format!(
                "{up}{CONFIG_FILE_NAME}"
            ))));
        }
    }
    changed
}

/// The policy files of a gate run that `base...head` changes, each spelled as
/// its flag and the path the caller typed. A relative path is read from `root`.
pub(crate) fn changed_policy_files(
    root: &Path,
    policies: &[(&str, Option<&Path>)],
    base: &str,
    head: &str,
) -> Vec<String> {
    policies
        .iter()
        .filter_map(|(flag, path)| Some((flag, (*path)?)))
        .filter(|(_, path)| {
            let path = root.join(path);
            match (
                path.parent(),
                path.file_name().and_then(|name| name.to_str()),
            ) {
                (Some(directory), Some(name)) => range_changes_file(directory, name, base, head),
                _ => false,
            }
        })
        .map(|(flag, path)| format!("{flag} {}", path.display()))
        .collect()
}

/// Whether `base...head` changes the file `name` directly in `directory`. A
/// Git failure reads as unchanged: the review diff over the same range has
/// already succeeded, and a guess here would name a change nobody made.
fn range_changes_file(directory: &Path, name: &str, base: &str, head: &str) -> bool {
    let range = format!("{base}...{head}");
    crate::git::run_git_output_with_deadline(
        directory,
        &[
            "diff",
            "--no-ext-diff",
            "--no-renames",
            "--name-only",
            "-z",
            &range,
            "--",
            &format!(":(literal){name}"),
        ],
        Some(CONFIG_QUERY_TIMEOUT),
    )
    .is_ok_and(|output| output.status.success() && !output.stdout.is_empty())
}

#[cfg(test)]
#[path = "review_config_scope/tests.rs"]
mod tests;
