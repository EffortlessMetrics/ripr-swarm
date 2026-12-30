//! Which related tests the analyzed diff adds (#20302).
//!
//! Read from the run's own changed-line index, the parsed diff the counts
//! come from, so nothing here asks Git again. A test counts as added when
//! the line its row names (where the test starts) is a line the diff added.
//! An older test edited in place does not count: its first line is unchanged,
//! and ripr cannot tell from line sets alone which test an edited line
//! belongs to. That errs toward asking for a test, never toward finishing.

use crate::analysis_outcome::ChangedLineIndex;
use crate::app::CheckOutput;
use crate::domain::RelatedTest;

/// The added-test reading of one run.
pub(super) struct AddedTests<'a> {
    index: &'a ChangedLineIndex,
}

impl<'a> AddedTests<'a> {
    /// `None` when the run carries no changed-line index, as a replayed
    /// artifact does: then nothing is known about which tests are new.
    pub(super) fn of(output: &'a CheckOutput) -> Option<Self> {
        let index = output.analysis_outcome.as_ref()?.changed_lines.as_ref()?;
        Some(Self { index })
    }

    /// Whether the diff added the line `test` starts on.
    pub(super) fn contains(&self, test: &RelatedTest) -> bool {
        self.index
            .lines_of(&crate::analysis::stable_path_text(&test.file))
            .is_some_and(|lines| lines.contains(&test.line))
    }
}
