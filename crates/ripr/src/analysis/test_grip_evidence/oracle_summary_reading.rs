//! Plain-language reading of the strongest-oracle discriminate summary (#17340).
//!
//! `discriminate_evidence` records `Strongest oracle for seam kind `k` is `s`
//! (note)[; contradictions]` as the stage's evidence-path summary. That string
//! stays the machine and corpus record, but `ripr pilot` printed it verbatim as
//! its "why it matters" line, so a newcomer read `field_construction` and
//! `(kind-match true)` beside "tests only loosely check this", with no word on
//! what the tests miss. This module owns both the summary's parts and their
//! reading, so a renderer never parses another module's prose.

use crate::domain::StageState;

/// The fixed start of every strongest-oracle discriminate summary.
pub(crate) const STRONGEST_ORACLE_SUMMARY_PREFIX: &str = "Strongest oracle for seam kind";

/// The parenthetical when the best oracle's kind matches the seam but its call
/// does not reach the seam's branch (#14496).
pub(crate) const BRANCH_WITHHELD_NOTE: &str =
    "kind matches; the call does not reach the seam's branch";

/// What the summary says, in words a person can act on, or `None` when the
/// summary is not a strongest-oracle summary this module wrote. `subject` is
/// the renderer's plain name for the seam kind ("struct field", "comparison").
/// Any statically contradicted assertions the producer appended stay as they
/// are: they already name the test and the value.
pub(crate) fn plain_strongest_oracle_reading(
    summary: &str,
    state: &StageState,
    subject: &str,
) -> Option<String> {
    let rest = summary
        .trim()
        .strip_prefix(STRONGEST_ORACLE_SUMMARY_PREFIX)?;
    let open = rest.find(" (")?;
    // ` `kind` is `strength`` splits on backticks into
    // ["", kind, " is ", strength, ""].
    let strength = rest[..open].split('`').nth(3)?;
    let after = &rest[open + 2..];
    let close = after.find(')')?;
    let note = &after[..close];
    let contradictions = after[close + 1..].strip_prefix("; ").unwrap_or("").trim();
    let reading = match (note, strength) {
        // A Yes stage means some related assertion discriminates the seam.
        // The parenthetical describes the best-ranked oracle, which need not
        // be that one, so a Yes reading never borrows its strength or note.
        _ if *state == StageState::Yes => {
            format!("a related test appears to check this {subject}")
        }
        (_, "none") => format!("no related test has an assertion that checks this {subject}"),
        (_, "unknown") => {
            format!("ripr could not grade the related tests' assertions against this {subject}")
        }
        (super::OWNER_VALUE_MASKED_SEAM_NOTE, _) => format!(
            "the related assertion discards or masks the returned value, so it cannot see a change to this {subject}"
        ),
        (BRANCH_WITHHELD_NOTE, _) => format!(
            "a related test has a {strength} assertion, but its calls do not reach the branch that holds this {subject}"
        ),
        ("kind-match true", "weak" | "smoke") => {
            format!("the related assertions are only {strength} checks of this {subject}")
        }
        ("kind-match true", _) => format!(
            "related tests have {strength} assertions, but ripr found none that checks this {subject} itself"
        ),
        ("kind-match false", _) => format!(
            "the strongest related assertion ({strength}) checks a different kind of value than this {subject}"
        ),
        _ => return None,
    };
    if contradictions.is_empty() {
        Some(reading)
    } else {
        Some(format!("{reading}; {contradictions}"))
    }
}

#[cfg(test)]
mod tests;
