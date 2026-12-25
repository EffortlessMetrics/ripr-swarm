//! Tests whose body lies in lines the diff adds or changes (#8387).
//!
//! A commit that edits production code and adds or edits a test in the same
//! diff has told us which test its author wrote for the change. That is a
//! ranking signal, not a relation: it never admits a test into a related-test
//! list and never raises a relation's confidence, so no classification,
//! reach credit or oracle credit can move because of it. It only decides which
//! of the tests that are already candidates leads.
//!
//! [`DiffTouchedTests::touches_test_or_helper`] is read for one more question
//! (#21004): whether a test can be held to have passed before the change.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::related_tests::normalize_path;
use crate::analysis::diff::ChangedFile;
use crate::analysis::facts::{FunctionSourceRole, FunctionSummary, TestSummary};

/// The tests, by file and start line, that contain a line the diff adds or
/// changes (new-file side).
#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct DiffTouchedTests {
    starts: BTreeSet<(String, usize)>,
    /// Test helpers, by name and file, that contain such a line.
    helpers: BTreeSet<(String, String)>,
}

impl DiffTouchedTests {
    pub(in crate::analysis) fn from_changed_files<'a>(
        files: impl IntoIterator<Item = &'a ChangedFile>,
        tests: impl IntoIterator<Item = &'a TestSummary>,
    ) -> Self {
        let added_lines = added_lines_by_file(files);
        let mut starts = BTreeSet::new();
        if !added_lines.is_empty() {
            for test in tests {
                let file = normalize_path(&test.file);
                let Some(lines) = added_lines.get(&file) else {
                    continue;
                };
                if holds_a_line(lines, test.start_line, test.end_line) {
                    starts.insert((file, test.start_line));
                }
            }
        }
        Self {
            starts,
            helpers: BTreeSet::new(),
        }
    }

    /// Also records the test helpers the diff edits: functions of a test
    /// module, and functions of a file under `tests/`.
    pub(in crate::analysis) fn with_helpers<'a>(
        mut self,
        files: impl IntoIterator<Item = &'a ChangedFile>,
        functions: impl IntoIterator<Item = &'a FunctionSummary>,
    ) -> Self {
        let added_lines = added_lines_by_file(files);
        if added_lines.is_empty() {
            return self;
        }
        for function in functions {
            let file = normalize_path(&function.file);
            let in_tests = function.source_role == FunctionSourceRole::CfgTestModule
                || function.source_role == FunctionSourceRole::Production
                    && tests_directory(&file).is_some();
            if in_tests
                && added_lines.get(&file).is_some_and(|lines| {
                    holds_a_line(lines, function.start_line, function.end_line)
                })
            {
                self.helpers.insert((function.name.clone(), file));
            }
        }
        self
    }

    /// Whether this diff edits `test` itself or a test helper it calls: one of
    /// its own file, or a shared one in a directory below its `tests/`.
    /// `owner_name` is the changed function, which is no helper.
    pub(in crate::analysis) fn touches_test_or_helper(
        &self,
        test: &TestSummary,
        owner_name: &str,
    ) -> bool {
        if self.touches(&test.file, test.start_line) {
            return true;
        }
        if self.helpers.is_empty() {
            return false;
        }
        let test_file = normalize_path(&test.file);
        self.helpers.iter().any(|(name, file)| {
            name != owner_name
                && (*file == test_file || is_shared_by(file, &test_file))
                && test.calls.iter().any(|call| call.name == *name)
        })
    }

    /// Whether the test starting at `start_line` of `file` contains a line
    /// this diff adds or changes. A pure removal touches no test.
    pub(in crate::analysis) fn touches(&self, file: &Path, start_line: usize) -> bool {
        !self.starts.is_empty() && self.starts.contains(&(normalize_path(file), start_line))
    }

    #[cfg(test)]
    pub(in crate::analysis) fn is_empty(&self) -> bool {
        self.starts.is_empty()
    }
}

/// The new-side lines the diff adds, sorted, by file.
fn added_lines_by_file<'a>(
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

fn holds_a_line(lines: &[usize], start: usize, end: usize) -> bool {
    lines
        .get(lines.partition_point(|line| *line < start))
        .is_some_and(|line| *line <= end)
}

/// `tests` or `crates/a/tests` of a file below it, and the rest of its path.
fn tests_directory(file: &str) -> Option<(&str, &str)> {
    file.strip_prefix("tests/")
        .map(|rest| ("tests", rest))
        .or_else(|| {
            file.split_once("/tests/")
                .filter(|(before, _)| !before.split('/').any(|part| part == "src"))
        })
}

/// `tests/common/mod.rs` is a module of the test files above it. A file
/// directly in `tests/` is a target of its own.
fn is_shared_by(helper_file: &str, test_file: &str) -> bool {
    tests_directory(helper_file)
        .zip(tests_directory(test_file))
        .is_some_and(|((helper_root, rest), (test_root, _))| {
            helper_root == test_root && rest.contains('/')
        })
}

#[cfg(test)]
mod tests;
