#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{
    CHECK_BY_HAND, CHECK_TESTS_FIRST, digest_missing_entry, drop_repeated_step, labeled_prose,
    unlinked_owner_step, unrouted,
};
use crate::domain::{ExposureClass, LanguageId};
use crate::output::human::tests::unknown_finding;

const PRODUCER_STEP: &str = "Python preview: no statically linked test calls `price(`; check the existing tests for a call ripr does not trace, and if none runs it, add a test that calls the changed owner with an exact return-value assertion, run the project's native Python test command, then rerun `ripr check` to refresh the finding.";
const DIGEST: &str = "  File: a.py:1\n  Next step — Python preview: no statically linked test calls\n    `price(`; check the existing tests\n  Evidence: reach no\n";

#[test]
fn the_instruction_comes_before_the_reason_and_the_refusing_commands() {
    assert_eq!(
        unrouted(CHECK_BY_HAND, " (no test found):"),
        "  Safe next action: check by hand whether a test observes this change, then rerun `ripr check`. No repair is started for this finding (no test found): `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it\n"
    );
}

#[test]
fn an_uncalled_python_owner_gets_one_instruction_that_keeps_owner_and_assertion() {
    let mut finding = unknown_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.language = Some(LanguageId::Python);
    finding.recommended_next_step = Some(PRODUCER_STEP.to_string());
    let step = unlinked_owner_step(&finding).unwrap_or_default();
    assert_eq!(
        step,
        "check the existing tests for one that already runs `price`; if none does, add one that calls it with an exact return-value assertion and run the project's Python tests"
    );

    let mut digest = DIGEST.to_string();
    drop_repeated_step(&finding, &unrouted(&step, ":"), &mut digest);
    assert_eq!(digest, "  File: a.py:1\n  Evidence: reach no\n");

    // An action line that says something else leaves the paragraph in place.
    let mut kept = DIGEST.to_string();
    drop_repeated_step(&finding, &unrouted(CHECK_BY_HAND, ":"), &mut kept);
    assert_eq!(kept, DIGEST);
}

#[test]
fn any_other_finding_or_wording_keeps_its_next_step() {
    let mut finding = unknown_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.language = Some(LanguageId::Python);
    finding.recommended_next_step = Some("Python preview: write a first test.".to_string());
    assert_eq!(unlinked_owner_step(&finding), None);
    finding.recommended_next_step = Some(PRODUCER_STEP.to_string());
    finding.class = ExposureClass::WeaklyExposed;
    assert_eq!(unlinked_owner_step(&finding), None);
    finding.class = ExposureClass::NoStaticPath;
    finding.language = Some(LanguageId::TypeScript);
    assert_eq!(unlinked_owner_step(&finding), None);
}

/// #23528: the `Missing check` keeps what ripr found and leaves the
/// instruction to the action line, but only under one that gives it.
#[test]
fn a_missing_check_leaves_the_instruction_to_the_action_line() {
    let fact = "ripr found no Python test that references `price(`; a test may still run it through a caller, class or fixture ripr does not trace";
    let mut finding = unknown_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.language = Some(LanguageId::Python);
    finding.missing = vec![format!("{fact}{CHECK_TESTS_FIRST}.")];
    let (label, value) = digest_missing_entry(&finding).unwrap_or_default();
    let digest = labeled_prose(&label, &value);
    assert!(value.ends_with(CHECK_TESTS_FIRST), "{value}");

    let mut short = digest.clone();
    let action = unrouted("check whether an existing test already runs it", ":");
    drop_repeated_step(&finding, &action, &mut short);
    assert_eq!(short, labeled_prose(&label, fact));

    let mut kept = digest.clone();
    drop_repeated_step(&finding, &unrouted(CHECK_BY_HAND, ":"), &mut kept);
    assert_eq!(kept, digest);
}
