//! Finds what `ripr.toml` kept out of a diff-scoped review (#21216).

use crate::analysis::language::GeneratedRustSources;
use crate::config::{CONFIG_FILE_NAME, RiprConfig, enclosing_config_directories};
use crate::output::review_comments::{ReviewConfigScope, display_paths, normalize_path_text};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The diff that found the range already ran, so this path-limited query is
/// near-instant; the bound only stops a stalled Git.
const CONFIG_QUERY_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) fn review_config_scope(
    root: &Path,
    config: &RiprConfig,
    diff: &crate::analysis::ParsedDiff,
    base: &str,
    head: &str,
) -> ReviewConfigScope {
    let generated = GeneratedRustSources::for_repo(root, &config.languages().rust);
    let excluded = diff
        .changed_files
        .iter()
        .filter(|file| !(file.added_lines.is_empty() && file.removed_lines.is_empty()))
        .map(|file| &file.path)
        .filter(|path| !diff.deleted_paths.contains(path))
        .filter(|path| generated.is_configured_pattern_exclusion(path))
        .cloned()
        .collect::<Vec<PathBuf>>();
    ReviewConfigScope {
        excluded_files: display_paths(&excluded),
        changed_config_files: changed_config_files(root, diff, base, head),
    }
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
        if range_changes_config(directory, base, head) {
            let up = "../".repeat(index + 1);
            changed.push(normalize_path_text(Path::new(&format!(
                "{up}{CONFIG_FILE_NAME}"
            ))));
        }
    }
    changed
}

/// Whether `base...head` changes the `ripr.toml` directly in `directory`. A
/// Git failure reads as unchanged: the review diff over the same range has
/// already succeeded, and a guess here would name a change nobody made.
fn range_changes_config(directory: &Path, base: &str, head: &str) -> bool {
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
            CONFIG_FILE_NAME,
        ],
        Some(CONFIG_QUERY_TIMEOUT),
    )
    .is_ok_and(|output| output.status.success() && !output.stdout.is_empty())
}
