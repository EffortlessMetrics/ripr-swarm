#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "agent"))]
use super::*;

/// #16164: a proposal attempt's follow-up keeps the required
/// `--test-result FILE`, which `ripr continue` cannot carry; the display
/// form re-roots it like the continue form.
#[test]
fn proposal_after_phase_follow_up_keeps_the_focused_result_flag() {
    let persisted = "ripr agent repair --root /tmp/probe --attempt repair-attempt-de699662a4338840692e0700 --phase after --test-result FILE";
    assert_eq!(human_after_phase_follow_up(persisted), persisted);
    assert_eq!(
        human_after_phase_follow_up_for_display(persisted, "."),
        "ripr agent repair --root . --attempt repair-attempt-de699662a4338840692e0700 --phase after --test-result FILE"
    );
    // A checkout path that merely contains the flag text is not a proposal
    // command: the bounded projection still uses the portable root.
    let path_only = "ripr agent repair --root /tmp/x--test-result --attempt repair-attempt-de699662a4338840692e0700 --phase after";
    assert_eq!(
        human_after_phase_follow_up_for_display(path_only, "."),
        "ripr continue --root . --attempt repair-attempt-de699662a4338840692e0700"
    );
}

/// Ordinary after-phase follow-ups teach `ripr continue`; routes the
/// façade cannot run keep the persisted advanced spelling (#7879).
#[test]
fn ordinary_after_phase_follow_up_names_ripr_continue() {
    assert_eq!(
        human_after_phase_follow_up(
            "ripr agent repair --root /tmp/probe --attempt repair-attempt-de699662a4338840692e0700 --phase after"
        ),
        "ripr continue --root /tmp/probe --attempt repair-attempt-de699662a4338840692e0700"
    );
    assert_eq!(
        human_after_phase_follow_up(
            "ripr agent repair --root 'repo root' --attempt 'abc def' --phase after"
        ),
        "ripr continue --root 'repo root' --attempt 'abc def'"
    );
    let trust_bound = format!(
        "ripr agent repair --root . --attempt repair-attempt-0123456789abcdef01234567 --phase after{PYTHON_REPAIR_AUTHORIZATION_SUFFIX}"
    );
    assert_eq!(human_after_phase_follow_up(&trust_bound), trust_bound);
    let store_bound =
        "ripr agent repair --root . --store /tmp/store --attempt repair-attempt-aa --phase after";
    assert_eq!(human_after_phase_follow_up(store_bound), store_bound);
    let incomplete = "ripr agent repair --phase after";
    assert_eq!(human_after_phase_follow_up(incomplete), incomplete);
}
