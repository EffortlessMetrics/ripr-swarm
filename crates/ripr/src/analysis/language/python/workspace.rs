use super::source_utils::normalized_path;
use super::{LanguageAdapter, PythonAdapter, PythonOwner};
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
    visit_workspace_with_handwritten(
        root,
        root,
        handwritten,
        excluded_file_patterns,
        &mut |file| out.push(file),
    );
    out.sort();
    out
}

/// Streams each admitted file to `sink` in directory order, so a caller
/// that bounds what it keeps never holds the whole walk (#10594). Returns
/// whether it passed over a place that may hold the project's own tests: a
/// folder named like build output, vendored code or an environment that is
/// none, a file `excluded_file_patterns` names, a test file with a generated
/// name, a link, or a folder or entry it could not read.
pub(super) fn visit_workspace_with_handwritten(
    root: &Path,
    dir: &Path,
    handwritten: &[String],
    excluded_file_patterns: &[String],
    sink: &mut dyn FnMut(PathBuf),
) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };
    let mut skipped_test_places = false;
    for entry in entries {
        let Ok(entry) = entry else {
            skipped_test_places = true;
            continue;
        };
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
            skipped_test_places |= may_hold_own_tests(name, &path);
            continue;
        }
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => {
                skipped_test_places = true;
                continue;
            }
        };
        if file_type.is_dir() {
            skipped_test_places |= visit_workspace_with_handwritten(
                root,
                &path,
                handwritten,
                excluded_file_patterns,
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
            } else if adapter.accepts_path(&path) {
                skipped_test_places |= !is_detectable_generated_python_path(&path)
                    || super::source_utils::is_test_file(&relative);
            }
        } else if file_type.is_symlink() {
            skipped_test_places |= path.is_dir() || PythonAdapter.accepts_path(&path);
        }
    }
    skipped_test_places
}

/// Whether the excluded folder `path` may hold the project's own tests. The
/// folders a tool names never do, nor does a virtual environment.
fn may_hold_own_tests(name: &str, path: &Path) -> bool {
    match name {
        "build" | "dist" | "vendor" => path.is_dir(),
        "env" | "venv" => path.is_dir() && !path.join("pyvenv.cfg").exists(),
        _ => false,
    }
}

pub(super) fn line_is_in_ranges(line: usize, ranges: &[RangeInclusive<usize>]) -> bool {
    ranges.iter().any(|range| range.contains(&line))
}
