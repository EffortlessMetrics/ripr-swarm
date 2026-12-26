//! Which lines a diff adds, and which test files share a helper file.

use std::collections::BTreeMap;

use super::normalize_path;
use crate::analysis::diff::ChangedFile;

/// The new-side lines the diff adds, sorted, by file.
pub(super) fn added_lines_by_file<'a>(
    files: impl IntoIterator<Item = &'a ChangedFile>,
) -> BTreeMap<String, Vec<usize>> {
    let mut added_lines: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for file in files {
        if file.added_lines.is_empty() {
            continue;
        }
        let lines = added_lines.entry(normalize_path(&file.path)).or_default();
        lines.extend(file.added_lines.iter().map(|line| line.new_side_line));
    }
    for lines in added_lines.values_mut() {
        lines.sort_unstable();
        lines.dedup();
    }
    added_lines
}

pub(super) fn holds_a_line(lines: &[usize], start: usize, end: usize) -> bool {
    lines
        .get(lines.partition_point(|line| *line < start))
        .is_some_and(|line| *line <= end)
}

/// `tests` or `crates/a/tests` of a file below it, and the rest of its path.
pub(super) fn tests_directory(file: &str) -> Option<(&str, &str)> {
    file.strip_prefix("tests/")
        .map(|rest| ("tests", rest))
        .or_else(|| {
            file.split_once("/tests/")
                .filter(|(before, _)| !before.split('/').any(|part| part == "src"))
        })
}

/// `tests/common/mod.rs` is a module of the test files above it. A file
/// directly in `tests/` is a target of its own.
pub(super) fn is_shared_by(helper_file: &str, test_file: &str) -> bool {
    tests_directory(helper_file)
        .zip(tests_directory(test_file))
        .is_some_and(|((helper_root, rest), (test_root, _))| {
            helper_root == test_root && rest.contains('/')
        })
}
