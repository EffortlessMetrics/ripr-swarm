#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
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
        crate::analysis::test_grip_evidence::OWNER_VALUE_MASKED_SEAM_NOTE
    );
    let branch =
        format!("Strongest oracle for seam kind `return_value` is `weak` ({BRANCH_WITHHELD_NOTE})");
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
