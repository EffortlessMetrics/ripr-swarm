//! One sentence per examined test saying why it would not notice the change.
//!
//! The analyzer records the fact as a [`RelatedTestMiss`]; this module is the
//! single place that turns it into prose, so human, JSON, LSP and agent output
//! say the same thing about the same test.

use crate::domain::{
    Finding, LanguageId, ProbeFamily, RelatedTest, RelatedTestMiss, RelationReason,
};

/// Why a TypeScript or JavaScript assertion's observation stays unconfirmed.
const SCRIPT_OBSERVATION_UNCONFIRMED: &str =
    "the preview adapter could not confirm that this assertion observes the changed behavior";

/// Why a weak row whose assertion compares a value with its own copy misses.
const SELF_COMPARISON_NOT_ESTABLISHED: &str = "compares a value with its own copy; static analysis did not establish that this discriminates the changed behavior";

/// Strength-only row pick kept for non-script callers and legacy tests.
///
/// TypeScript/JavaScript preview surfaces must use
/// [`typescript_script_preview_related_test`] instead (#5505).
#[cfg(test)]
pub(crate) fn strongest_related_test(tests: &[RelatedTest]) -> Option<&RelatedTest> {
    let mut best: Option<&RelatedTest> = None;
    for test in tests {
        if best.is_none_or(|current| test.oracle_strength.rank() > current.oracle_strength.rank()) {
            best = Some(test);
        }
    }
    best
}

/// The row the human `Related test` headline names for one finding.
pub(crate) fn headline_related_test_for_finding(finding: &Finding) -> Option<&RelatedTest> {
    if matches!(
        finding.language,
        Some(LanguageId::TypeScript | LanguageId::JavaScript)
    ) {
        return typescript_script_preview_related_test(finding);
    }
    // #14027: a Python finding prefers a same-strength row in a test file the
    // diff changed over a later-sorting untouched file; otherwise first row.
    crate::domain::python_headline_related_test(finding)
}

/// Legacy entry point for table tests that only hold related-test rows.
///
/// Script findings should prefer [`headline_related_test_for_finding`] or
/// [`typescript_script_preview_related_test`].
#[cfg(test)]
pub(crate) fn headline_related_test(
    language: Option<LanguageId>,
    tests: &[RelatedTest],
) -> Option<&RelatedTest> {
    if matches!(
        language,
        Some(LanguageId::TypeScript | LanguageId::JavaScript)
    ) {
        return strongest_related_test(tests);
    }
    tests.first()
}

/// The one TypeScript/JavaScript preview related-test row shared by the check
/// headline, preview card, packet projection, JSON oracle summary and miss
/// explanation (#11228 tie-break, #5505 family-aware evidence).
pub(crate) fn typescript_script_preview_related_test(finding: &Finding) -> Option<&RelatedTest> {
    crate::domain::typescript_script_preview_related_test(finding)
}

/// Short reason the test misses the changed behavior, or `None` when the
/// analyzer did not establish one.
///
/// Row-specific detail comes only from the row's own
/// [`RelatedTest::miss_support`] and the finding's typed `family` (#5564);
/// this never reads the finding-wide `missing_discriminators`, so a fact the
/// producer did not attach to this row cannot be borrowed. Absent support
/// renders the generic wording.
pub(crate) fn related_test_miss_reason(test: &RelatedTest, family: &ProbeFamily) -> Option<String> {
    Some(match test.miss? {
        RelatedTestMiss::NoCallPath => match test.relation_reason.and_then(link_label) {
            Some(link) => {
                format!("no established call path to the changed code; linked by {link} only")
            }
            None => "no established call path to the changed code".to_string(),
        },
        RelatedTestMiss::NoAssertion => "has no assertion".to_string(),
        RelatedTestMiss::AssertionNotObserving => {
            "asserts, but not on the changed value".to_string()
        }
        RelatedTestMiss::AssertionNotCredited => {
            "assertion not credited: ripr could not establish that this assertion counts here"
                .to_string()
        }
        // #15337: the Rust producer names the construct the assertion sits
        // in when every refusal of the row agrees on it.
        RelatedTestMiss::AssertionInert => match &test.miss_support {
            Some(support) => format!(
                "assertion inert: this test's assertion is inside {}",
                one_line(&support.value)
            ),
            None => "assertion inert: this test's assertion has a shape that can keep it from running as a standard check here"
                .to_string(),
        },
        RelatedTestMiss::AssertionAdmissionUnproven => {
            "assertion admission unproven: ripr could not establish that this assertion counts here"
                .to_string()
        }
        // #13037 review: an equality between a value and its own copy is
        // capped by the analyzer because ripr did not establish that it
        // discriminates, not because the assertion was shown to be too
        // weak. A NaN payload can make it fail (#16227), so say only what
        // static analysis did not establish. Wording only: the grade stands.
        RelatedTestMiss::WeakAssertion
            if test
                .oracle
                .as_deref()
                .is_some_and(crate::analysis::compares_value_with_its_own_copy) =>
        {
            SELF_COMPARISON_NOT_ESTABLISHED.to_string()
        }
        RelatedTestMiss::WeakAssertion => {
            "assertion too weak to tell the old behavior from the new".to_string()
        }
        // #5508: an unknown observation edge, not an established miss. Only
        // `assertion_not_observing` claims the assertion observes something
        // else.
        RelatedTestMiss::ObservationUnconfirmed => {
            // #11229: a TypeScript or JavaScript row is read from file text by
            // the preview adapter, which never runs the code. Say why the
            // observation is unknown instead of repeating the generic
            // sentence. Wording only: the verdict and credit are unchanged.
            if is_script_file(&test.file) {
                SCRIPT_OBSERVATION_UNCONFIRMED.to_string()
            } else {
                "ripr could not confirm that this assertion observes the changed behavior"
                    .to_string()
            }
        }
        // The wording of `missing_input` follows the finding's typed probe
        // family, never the punctuation of the support value: a guard the
        // input never enters (side-effect or call-deletion), a predicate or
        // returned-comparison boundary the input never reaches, or an arm no
        // input selects. A family with no input reading keeps the generic
        // sentence even when support is present.
        RelatedTestMiss::MissingInput => {
            let value = test
                .miss_support
                .as_ref()
                .map(|support| one_line(&support.value));
            // A TypeScript or JavaScript row is read from one file's text, so
            // its input reading is "seen", never the absolute "no test input"
            // the Rust and Python producers can stand behind (#10040).
            if is_script_file(&test.file) {
                return Some(match (family, value) {
                    (ProbeFamily::SideEffect | ProbeFamily::CallDeletion, Some(value)) => {
                        format!("no input this test passes was seen entering `{value}`")
                    }
                    (ProbeFamily::Predicate | ProbeFamily::ReturnValue, Some(value)) => {
                        format!("no input this test passes was seen reaching `{value}`")
                    }
                    (ProbeFamily::MatchArm, Some(value)) => {
                        format!("no input this test passes was seen selecting arm `{value} =>`")
                    }
                    _ => "no input this test passes was seen reaching the changed boundary"
                        .to_string(),
                });
            }
            match (family, value) {
                (ProbeFamily::SideEffect | ProbeFamily::CallDeletion, Some(value)) => {
                    format!("no test input enters `{value}`")
                }
                (ProbeFamily::Predicate | ProbeFamily::ReturnValue, Some(value)) => {
                    format!("no test input reaches `{value}`")
                }
                (ProbeFamily::MatchArm, Some(value)) => {
                    format!("no test input selects arm `{value} =>`")
                }
                _ => "no test input reaches the changed boundary".to_string(),
            }
        }
        RelatedTestMiss::MissingExactAssertion => match test.miss_support.as_ref() {
            Some(support) => format!("no assertion pins `{}`", one_line(&support.value)),
            None => "no assertion pins the exact changed value".to_string(),
        },
    })
}

/// Whether a row's test file is TypeScript or JavaScript, which read a test
/// from a single file's text.
fn is_script_file(file: &std::path::Path) -> bool {
    file.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"
            )
        })
}

/// The oracle phrase of a related-test row, after "uses". A strength of
/// `unknown` means the assertion was not graded against this probe (the
/// probe family has no typed oracle relationships), not that the assertion
/// itself is of unknown quality (#8388); `none` means the test has no oracle
/// at all (#8747).
pub(crate) fn oracle_projection(
    strength: &crate::domain::OracleStrength,
    kind: &crate::domain::OracleKind,
    has_assertion: bool,
) -> String {
    use crate::domain::{OracleKind, OracleStrength};
    match (strength, kind) {
        (OracleStrength::None, _) => "no oracle".to_string(),
        // A row with no selected assertion has no oracle to describe.
        (OracleStrength::Unknown, OracleKind::Unknown) if !has_assertion => "no oracle".to_string(),
        (OracleStrength::Unknown, OracleKind::Unknown) => {
            "an unclassified oracle, not graded against this probe".to_string()
        }
        (OracleStrength::Unknown, kind) => format!(
            "{} oracle, not graded against this probe",
            kind.as_str().replace('_', " ")
        ),
        (strength, kind) => format!(
            "{} oracle",
            crate::output::oracle_phrase::oracle_phrase(
                strength.as_str(),
                &kind.as_str().replace('_', " ")
            )
        ),
    }
}

/// The word placed before the reason. An unconfirmed observation is an
/// unknown, so it is not introduced as a miss (#5508).
pub(crate) fn related_test_miss_label(test: &RelatedTest) -> &'static str {
    match test.miss {
        Some(RelatedTestMiss::ObservationUnconfirmed) => "unconfirmed",
        _ => "misses",
    }
}

/// The assertion text a miss was judged by, on one line and without the
/// statement's trailing `;`, for quoting after the reason.
pub(crate) fn checked_assertion_text(oracle: &str) -> String {
    one_line(oracle)
        .trim_end_matches(';')
        .trim_end()
        .to_string()
}

fn link_label(reason: RelationReason) -> Option<&'static str> {
    match reason {
        RelationReason::SameTestFile => Some("file location"),
        RelationReason::SameModule => Some("module location"),
        RelationReason::OwnerNamedTest | RelationReason::WeakTokenSubstring => Some("name"),
        _ => None,
    }
}

/// Human-output spelling of assertion or value text that must stay on one
/// evidence row: text that spans lines (a snapshot body, a closure test
/// body, a multi-line string literal) collapses its whitespace the way the
/// `checked` row does; single-line text is returned byte-for-byte (#9165).
pub(crate) fn single_line_evidence_text(value: &str) -> String {
    if value.contains(['\n', '\r']) {
        one_line(value)
    } else {
        value.to_string()
    }
}

fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests;
