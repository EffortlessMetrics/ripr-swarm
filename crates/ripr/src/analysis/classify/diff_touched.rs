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
use edited_lines::{added_lines_by_file, holds_a_line, is_shared_by, tests_directory};

mod edited_lines;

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
        let added_lines: BTreeMap<String, Vec<usize>> = added_lines_by_file(files);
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

/// How many lines the diff adds and removes in each file, over every changed
/// file (#18826). A rendering credit reads the old constructor, struct and
/// `Display` impl as the new ones with one line swapped back, which holds only
/// when the diff changes no other line of any file those sources live in.
#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct ChangedLineCounts {
    by_file: BTreeMap<String, (usize, usize)>,
    /// The words that follow `fn` on a removed line of any file (#21971).
    removed_functions: BTreeSet<String>,
    /// A removed line ends in `fn`, so its name is on a line not read here, or
    /// also holds a block comment, which may stand before the name.
    removes_unread_function: bool,
}

impl ChangedLineCounts {
    pub(in crate::analysis) fn from_changed_files<'a>(
        files: impl IntoIterator<Item = &'a ChangedFile>,
    ) -> Self {
        let mut by_file: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        let mut removed_functions = BTreeSet::new();
        let mut removes_unread_function = false;
        for file in files {
            for removed in &file.removed_lines {
                let mut words = removed
                    .text
                    .split(|character: char| !character.is_alphanumeric() && character != '_')
                    .filter(|word| !word.is_empty())
                    .peekable();
                while let Some(word) = words.next() {
                    if word != "fn" {
                        continue;
                    }
                    // `fn /* note */ name(`: a word of the comment follows.
                    removes_unread_function |= removed.text.contains("/*");
                    match words.peek() {
                        // `fn r(` or `fn r#name(`: the split drops the `#`,
                        // so both words count.
                        Some(&"r") => {
                            words.next();
                            removed_functions.insert("r".to_string());
                            removed_functions.extend(words.peek().map(ToString::to_string));
                        }
                        Some(name) => {
                            removed_functions.insert((*name).to_string());
                        }
                        None => removes_unread_function = true,
                    }
                }
            }
            let counts = by_file.entry(normalize_path(&file.path)).or_default();
            counts.0 += file.added_lines.len();
            counts.1 += file.removed_lines.len();
        }
        Self {
            by_file,
            removed_functions,
            removes_unread_function,
        }
    }

    /// Whether the diff may remove a declaration of a function named `name`
    /// from any file. Comments and strings count.
    pub(in crate::analysis) fn may_remove_function(&self, name: &str) -> bool {
        self.removes_unread_function
            || self
                .removed_functions
                .contains(name.strip_prefix("r#").unwrap_or(name))
    }

    /// The `(added, removed)` line counts of `file`; `(0, 0)` for a file the
    /// diff does not touch.
    pub(in crate::analysis) fn counts(&self, file: &Path) -> (usize, usize) {
        self.by_file
            .get(&normalize_path(file))
            .copied()
            .unwrap_or_default()
    }

    /// The normalized paths of every file the diff changes.
    pub(in crate::analysis) fn files(&self) -> impl Iterator<Item = &str> {
        self.by_file.keys().map(String::as_str)
    }
}

#[cfg(test)]
mod tests;
