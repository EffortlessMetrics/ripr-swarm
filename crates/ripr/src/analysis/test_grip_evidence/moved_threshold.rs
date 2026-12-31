//! A changed-line boundary seam read against the diff's old line (#20561).
//!
//! A seam is read from the head source alone, so for a raised threshold
//! (`total >= 100` -> `total >= 200`) its boundary is the head literal `200`.
//! An input of `200` gets the same result from the old and the new line, so a
//! test there does not tell them apart. `ripr check` reads this edit through
//! [`crate::analysis::classifier::moved_threshold_reading`] (#19067), which
//! names an input the two lines treat differently. A review reads the same
//! diff, so its changed-line seam takes that reading too: this module asks the
//! same function and decides nothing itself.
//!
//! The reading depends on the diff, so it is held by the evidence pass of one
//! review and never stored in the head-keyed seam cache.

use super::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::classifier::{moved_threshold_reading, owner_sole_change, same_source_file};
use crate::analysis::classify::MovedThreshold;
use crate::analysis::diff::ChangedFile;
use crate::analysis::seams::{RepoSeam, SeamKind};
use crate::config::TestHarnessRegistration;
use crate::domain::{Probe, ProbeFamily};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The changed lines a review reads its changed-line seams against.
pub(crate) struct ChangedLineReading {
    root: PathBuf,
    test_harnesses: Vec<TestHarnessRegistration>,
    files: Vec<(ChangedFile, OnceLock<ReadFile>)>,
}

/// One changed file as `ripr check` reads it: its lines realigned to the
/// index, and the probes of those lines.
struct ReadFile {
    changed: ChangedFile,
    probes: Vec<Probe>,
}

impl ChangedLineReading {
    pub(crate) fn new(
        root: &Path,
        files: &[ChangedFile],
        test_harnesses: &[TestHarnessRegistration],
    ) -> Self {
        Self {
            root: root.to_path_buf(),
            test_harnesses: test_harnesses.to_vec(),
            files: files
                .iter()
                .map(|file| (file.clone(), OnceLock::new()))
                .collect(),
        }
    }

    /// `seam` read at the comparison `ripr check` reads the boundary from, when the seam's line is the owner's only changed line
    /// and the edit moved its threshold. `None` for every other seam: an
    /// unchanged line, another kind, an operator-only edit, any other edit in
    /// the owner, or a line the diff's own probes do not read as this
    /// comparison.
    pub(super) fn boundary_seam<'t>(
        &self,
        seam: &RepoSeam,
        owner: Option<&FunctionSummary>,
        index: &RustIndex,
        related_tests: impl FnOnce() -> Vec<&'t TestSummary>,
    ) -> Option<RepoSeam> {
        if seam.kind() != SeamKind::PredicateBoundary {
            return None;
        }
        let owner = owner?;
        let line = seam.display_line();
        let mut on_file = self
            .files
            .iter()
            .filter(|(changed, _)| same_source_file(&changed.path, seam.file()));
        let (Some((changed, read)), None) = (on_file.next(), on_file.next()) else {
            return None;
        };
        // No added line here: the seam is on an unchanged line, and nothing
        // below is read for it.
        if !changed
            .added_lines
            .iter()
            .any(|added| added.new_side_line == line)
        {
            return None;
        }
        // The diff's own probes say what the edit is: the seam reads the
        // move only from the one predicate probe that is this comparison.
        let read = read.get_or_init(|| {
            let changed = crate::analysis::probes::realign_function_ends(changed, index);
            let probes = crate::analysis::probes::probes_for_file_with_relations(
                &self.root,
                &changed,
                index,
                &self.test_harnesses,
            )
            .into_iter()
            .map(|seeded| seeded.probe)
            .collect();
            ReadFile {
                changed: changed.into_owned(),
                probes,
            }
        });
        let old_line = owner_sole_change(&read.changed, owner, line)?;
        let mut matching = read.probes.iter().filter(|probe| {
            probe.location.line == line
                && matches!(probe.family, ProbeFamily::Predicate)
                && probe.expression.trim() == seam.expression().trim()
        });
        let (Some(probe), None) = (matching.next(), matching.next()) else {
            return None;
        };
        let tests = related_tests();
        match moved_threshold_reading(probe, owner, &read.changed, &old_line, &tests)? {
            MovedThreshold::ReadAt(stand_in) => Some(seam.read_at_boundary(stand_in.expression)),
            // #20308: no input tells the two versions apart, so there is no
            // other value to read; the seam keeps the head source's boundary.
            MovedThreshold::NoInputDiffers => None,
        }
    }
}
