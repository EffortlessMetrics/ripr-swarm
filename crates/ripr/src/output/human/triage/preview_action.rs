//! The action line of a preview finding that no `ripr` command will repair
//! (#20589).
//!
//! The line used to open with why no repair starts and which commands refuse,
//! about 200 characters, and to end with what the reader can do. The
//! instruction now comes first, in the form the lines that name a test
//! already had. The reason and the refusing commands follow it unchanged.

use super::super::sections::{digest_missing_entry, labeled_prose};
use crate::domain::{ExposureClass, Finding, LanguageId};

pub(super) const CHECK_BY_HAND: &str = "check by hand whether a test observes this change";

/// `step` first, then why no repair starts. `reason` carries its own
/// punctuation, such as ` (no Python test found):`.
pub(super) fn unrouted(step: &str, reason: &str) -> String {
    format!(
        "  Safe next action: {step}, then rerun `ripr check`. No repair is started for this finding{reason} `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it\n"
    )
}

/// The whole instruction for changed Python code that no test calls by name:
/// the owner and the kind of assertion come from the producer's `Next step`,
/// so the digest need not print that paragraph as well. `None` for any other
/// finding or wording, which keeps both lines.
pub(super) fn unlinked_owner_step(finding: &Finding) -> Option<String> {
    if finding.language != Some(LanguageId::Python) || finding.class != ExposureClass::NoStaticPath
    {
        return None;
    }
    let (owner, rest) = finding
        .recommended_next_step
        .as_deref()?
        .strip_prefix("Python preview: no statically linked test calls `")?
        .split_once("(`; check the existing tests for a call ripr does not trace, and if none runs it, add a test that calls the changed owner with ")?;
    let assertion = rest.strip_suffix(
        ", run the project's native Python test command, then rerun `ripr check` to refresh the finding.",
    )?;
    Some(format!(
        "check the existing tests for one that already runs `{owner}`; if none does, add one that calls it with {assertion} and run the project's Python tests"
    ))
}

/// What the producer's `Missing check` for uncalled Python code ends with. The
/// action line gives the same instruction, with the owner and the assertion.
const CHECK_TESTS_FIRST: &str = ". Check the existing tests before adding a pytest or unittest test that calls the changed owner";

/// Take out of the digest what the action line in `report` already says: the
/// `Next step` it was built from, and the instruction closing the `Missing
/// check` of Python code no test calls (#23528).
pub(super) fn drop_repeated_step(finding: &Finding, report: &str, digest: &mut String) {
    if unlinked_owner_step(finding).is_some_and(|step| report.contains(&step)) {
        super::top_gap_action::take_next_step_line(digest);
    }
    let looks_at_tests_first = report
        .lines()
        .rev()
        .find(|line| line.starts_with("  Safe next action: "))
        .is_some_and(|line| line.contains("existing test"));
    if looks_at_tests_first
        && let Some((label, value)) = digest_missing_entry(finding)
        && let Some(fact) = value.strip_suffix(CHECK_TESTS_FIRST)
    {
        *digest = digest.replacen(
            &labeled_prose(&label, &value),
            &labeled_prose(&label, fact),
            1,
        );
    }
}

#[cfg(test)]
mod tests;
