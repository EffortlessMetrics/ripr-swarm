//! Whether a caller-reported focused run covered the test the attempt's edit
//! added or changed (#16311).
//!
//! The focused-run gate credits any executed test defined in the selected
//! file, so a passing sibling test satisfies it. This reading compares the
//! file's executable tests at attempt start with those at finish and asks
//! whether a ran test is among the added or changed ones. It fails closed: a
//! start text it cannot recover exactly, a file that does not parse, a file
//! with an ambiguous duplicate test identity (such as `cfg` twins), an edit
//! that changed no test item, or a run with no attributed test all read as
//! `unknown`, never as covered.

use crate::edit_cage::AttemptBaseline;
use sha2::{Digest as _, Sha256};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

/// Whether the reported run included a test the edit added or changed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum EditedTestCoverage {
    /// A ran test is one the edit added or changed.
    Covered,
    /// The edit's added or changed tests are known and none of them ran.
    NotCovered,
    /// ripr could not tell which tests the edit added or changed.
    Unknown,
}

impl EditedTestCoverage {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Covered => "covered",
            Self::NotCovered => "not_covered",
            Self::Unknown => "unknown",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "covered" => Some(Self::Covered),
            "not_covered" => Some(Self::NotCovered),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// The selected file's text when the attempt began: the baseline index blob,
/// used only when its bytes hash to the baseline worktree digest, so a file
/// that was dirty or normalized at start reads as unrecoverable.
pub(crate) fn baseline_source(
    root: &Path,
    baseline: &AttemptBaseline,
    file: &str,
) -> Option<String> {
    let digest = baseline.worktree_digest(file)?;
    let object = baseline.index_entry(file)?.split_whitespace().nth(1)?;
    let output = crate::git::run_git_output_with_deadline_and_limit(
        root,
        &["cat-file", "blob", object],
        Duration::from_mins(1),
        4 * 1024 * 1024,
    )
    .ok()?;
    if !output.status.success() || format!("{:x}", Sha256::digest(&output.stdout)) != digest {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

/// File-internal names of the executable tests the edit added or whose body
/// changed. `None` when either text does not parse or defines an ambiguous
/// duplicate test identity, which the comparison cannot attribute.
pub(crate) fn edited_tests(file: &str, before: &str, after: &str) -> Option<BTreeSet<String>> {
    let path = Path::new(file);
    let before = crate::analysis::executable_test_function_bodies(path, before).ok()??;
    let after = crate::analysis::executable_test_function_bodies(path, after).ok()??;
    Some(
        after
            .into_iter()
            .filter(|(name, body)| before.get(name) != Some(body))
            .map(|(name, _)| name)
            .collect(),
    )
}

/// Whether any ran test is one of `edited`. `ran` holds the file-internal
/// names of the counted tests, attributed the way the focused-run gate
/// counted them; an empty `ran` means none could be attributed.
pub(crate) fn coverage(edited: Option<&BTreeSet<String>>, ran: &[&str]) -> EditedTestCoverage {
    let Some(edited) = edited else {
        return EditedTestCoverage::Unknown;
    };
    if edited.is_empty() || ran.is_empty() {
        return EditedTestCoverage::Unknown;
    }
    if ran.iter().any(|name| edited.contains(*name)) {
        EditedTestCoverage::Covered
    } else {
        EditedTestCoverage::NotCovered
    }
}

#[cfg(test)]
mod tests;
