use super::source_utils::normalized_path;
use super::{LanguageAdapter, PythonAdapter, PythonOwner};
use crate::analysis::language::first_test::{
    PythonWorkspaceWalkStats, note_python_pruned_directory, note_python_symlink,
};
use crate::config::{is_detectable_generated_python_path, is_python_excluded_dir_everywhere};
use std::{
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

pub(super) fn owner_for_changed_line<'a>(
    file: &Path,
    line: usize,
    owners: &'a [PythonOwner],
) -> Option<&'a PythonOwner> {
    let changed_file = normalized_path(file);
    let changed_name = last_path_segment(&changed_file);
    // This scan runs once per changed line over every workspace owner
    // (#10021, #12515), so each owner is first held to the cheap integer
    // line test, then to the component-wise Path compare for the common
    // same-spelling case. The normalizing compare stays the fallback for
    // divergent spellings (`\` vs `/`, a leading `./`), and it allocates, so
    // it only runs when the last path segment already matches:
    // `normalized_path` keeps the last segment, so a different one can never
    // normalize equal.
    owners
        .iter()
        .filter(|owner| {
            (line >= owner.start_line && line <= owner.end_line)
                || owner
                    .decorator_lines
                    .is_some_and(|(first, last)| line >= first && line <= last)
        })
        .filter(|owner| {
            owner.file.as_path() == file
                || last_path_segment(&owner.file.to_string_lossy()) == changed_name
                    && normalized_path(&owner.file) == changed_file
        })
        .min_by_key(|owner| (owner.span_width(), owner.specificity_rank()))
}

/// The shortest run of `owners` that holds every owner of `file`, in any of
/// its spellings. The owners of a file are collected together, so a lookup by
/// line that would read every function of the project reads one file's
/// (#20592). Another file's owner inside the run is harmless: each lookup
/// still compares the file.
pub(super) fn owners_around<'a>(file: &Path, owners: &'a [PythonOwner]) -> &'a [PythonOwner] {
    #[cfg(test)]
    OWNER_RUN_SCANS.with(|count| count.set(count.get() + 1));
    let wanted = normalized_path(file);
    let name = last_path_segment(&wanted);
    let of_file = |owner: &PythonOwner| {
        owner.file.as_path() == file
            || last_path_segment(&owner.file.to_string_lossy()) == name
                && normalized_path(&owner.file) == wanted
    };
    let Some(first) = owners.iter().position(of_file) else {
        return &[];
    };
    let last = owners.iter().rposition(of_file).unwrap_or(first);
    owners.get(first..=last).unwrap_or(owners)
}

#[cfg(test)]
thread_local! {
    /// Whole-list scans by [`owners_around`] on this thread.
    pub(super) static OWNER_RUN_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The text after the last `/` or `\` of a path spelling. Replacing `\`
/// with `/` and stripping leading `./` (what [`normalized_path`] does) keeps
/// it, so two spellings with different last segments never normalize equal.
fn last_path_segment(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The workspace walk with the `[languages.python] handwritten_files`
/// declarations (#7386): directories are still pruned at the excluded-name
/// boundary, except an ancestor of a declared hand-written file, which stays
/// reachable so the declared file is read and indexed.
#[cfg(test)]
pub(super) fn collect_workspace_python_files_with_handwritten(
    root: &Path,
    handwritten: &[String],
    excluded_file_patterns: &[String],
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut walk_stats = PythonWorkspaceWalkStats::default();
    visit_workspace_with_handwritten(
        root,
        root,
        handwritten,
        excluded_file_patterns,
        &mut walk_stats,
        &mut |file| out.push(file),
    );
    out.sort();
    out
}

/// Streams each admitted file to `sink` in directory order, so a caller
/// that bounds what it keeps never holds the whole walk (#10594).
pub(super) fn visit_workspace_with_handwritten(
    root: &Path,
    dir: &Path,
    handwritten: &[String],
    excluded_file_patterns: &[String],
    walk_stats: &mut PythonWorkspaceWalkStats,
    sink: &mut dyn FnMut(PathBuf),
) {
    let Ok(entries) = crate::analysis::committed_source::read_dir_at(dir) else {
        walk_stats.unlisted_entries = walk_stats.unlisted_entries.saturating_add(1);
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
        // Diff discovery prunes the config-owned excluded-directory
        // authority, including `vendor` (#3672): vendored Python is not
        // project or production source, so it never enters the diff-mode
        // working set. A declared hand-written file keeps its ancestor
        // directories reachable instead (#7386).
        if is_python_excluded_dir_everywhere(name)
            && !crate::config::declared_python_handwritten_under(handwritten, &relative)
        {
            if python_pruned_boundary_may_hold_indexed_tests(name) {
                note_python_pruned_directory(walk_stats, &path);
            }
            continue;
        }
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => {
                walk_stats.unlisted_entries = walk_stats.unlisted_entries.saturating_add(1);
                continue;
            }
        };
        if file_type.is_symlink() {
            note_python_symlink(walk_stats, &path);
            continue;
        }
        if file_type.is_dir() {
            visit_workspace_with_handwritten(
                root,
                &path,
                handwritten,
                excluded_file_patterns,
                walk_stats,
                sink,
            );
        } else if file_type.is_file() {
            let adapter = PythonAdapter;
            if adapter.accepts_path(&path)
                && !is_detectable_generated_python_path(&path)
                && !crate::config::path_matches_preview_excluded_patterns(
                    excluded_file_patterns,
                    &relative,
                )
                && (!crate::config::is_detectable_excluded_python_path(&relative)
                    || crate::config::is_declared_handwritten_python_path(handwritten, &relative))
            {
                sink(relative);
            }
        }
    }
}

pub(super) fn line_is_in_ranges(line: usize, ranges: &[RangeInclusive<usize>]) -> bool {
    ranges.iter().any(|range| range.contains(&line))
}

/// Pruned directory names whose skipped trees may still hold project tests
/// (#21966). Repository metadata such as `.git` is excluded from discovery
/// but must not count as an inconclusive skip.
fn python_pruned_boundary_may_hold_indexed_tests(name: &str) -> bool {
    matches!(name, "vendor" | "env" | "venv" | ".venv" | "build" | "dist")
}
