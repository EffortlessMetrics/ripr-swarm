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
mod tests {
    use super::*;

    fn read(summary: &str, state: StageState) -> Option<String> {
        plain_strongest_oracle_reading(summary, &state, "struct field")
    }

    #[test]
    fn kind_match_true_on_a_weak_stage_names_what_is_missing() {
        // The semver pilot top pick (#17340): strong related oracles, none
        // that discriminates the field.
        assert_eq!(
            read(
                "Strongest oracle for seam kind `field_construction` is `strong` (kind-match true)",
                StageState::Weak
            )
            .as_deref(),
            Some(
                "related tests have strong assertions, but ripr found none that checks this struct field itself"
            )
        );
    }

    #[test]
    fn kind_match_true_on_a_yes_stage_says_the_test_checks_it() {
        assert_eq!(
            read(
                "Strongest oracle for seam kind `field_construction` is `medium` (kind-match true)",
                StageState::Yes
            )
            .as_deref(),
            Some("a related test appears to check this struct field")
        );
        // The best-ranked oracle's kind can differ from the one that
        // discriminates; a Yes stage still reads as checked.
        assert_eq!(
            read(
                "Strongest oracle for seam kind `return_value` is `strong` (kind-match false)",
                StageState::Yes
            )
            .as_deref(),
            Some("a related test appears to check this struct field")
        );
    }

    #[test]
    fn each_producer_note_has_its_own_reading() {
        let masked = format!(
            "Strongest oracle for seam kind `return_value` is `weak` ({})",
            super::super::OWNER_VALUE_MASKED_SEAM_NOTE
        );
        let branch = format!(
            "Strongest oracle for seam kind `return_value` is `weak` ({BRANCH_WITHHELD_NOTE})"
        );
        let cases = [
            (
                masked.as_str(),
                "the related assertion discards or masks the returned value, so it cannot see a change to this struct field",
            ),
            (
                branch.as_str(),
                "a related test has a weak assertion, but its calls do not reach the branch that holds this struct field",
            ),
            (
                "Strongest oracle for seam kind `return_value` is `strong` (kind-match false)",
                "the strongest related assertion (strong) checks a different kind of value than this struct field",
            ),
            (
                "Strongest oracle for seam kind `return_value` is `smoke` (kind-match true)",
                "the related assertions are only smoke checks of this struct field",
            ),
            (
                "Strongest oracle for seam kind `return_value` is `none` (kind-match false)",
                "no related test has an assertion that checks this struct field",
            ),
            (
                "Strongest oracle for seam kind `return_value` is `unknown` (kind-match false)",
                "ripr could not grade the related tests' assertions against this struct field",
            ),
        ];
        for (summary, expected) in cases {
            assert_eq!(
                read(summary, StageState::Weak).as_deref(),
                Some(expected),
                "{summary}"
            );
        }
    }

    #[test]
    fn appended_contradictions_are_kept() {
        assert_eq!(
            read(
                "Strongest oracle for seam kind `return_value` is `weak` (kind-match true); test t pins 3",
                StageState::Weak
            )
            .as_deref(),
            Some("the related assertions are only weak checks of this struct field; test t pins 3")
        );
    }

    #[test]
    fn other_summaries_are_not_read() {
        for summary in [
            "No related tests; oracle cannot discriminate",
            "weak boundary oracle",
            "Strongest oracle for seam kind `x` is `strong` (a note this module never writes)",
            "",
        ] {
            assert_eq!(read(summary, StageState::Weak), None, "{summary}");
        }
    }
}
