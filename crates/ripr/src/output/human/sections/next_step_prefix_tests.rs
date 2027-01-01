#![cfg(not(ripr_lib_test_skip = "output"))]
use super::next_step_prefix;

#[test]
fn nested_producer_label_renders_with_dash() {
    // #7755: "Next step: TypeScript preview advisory: ..." stacks two colons.
    assert_eq!(
        next_step_prefix("TypeScript preview advisory: changed behavior is observed"),
        "  Next step — "
    );
    assert_eq!(
        next_step_prefix("Static limit `unsupported_syntax`: malformed input"),
        "  Next step — "
    );
}

#[test]
fn plain_prose_and_late_colon_keep_the_colon_form() {
    assert_eq!(
        next_step_prefix("add a co-located test that reaches the changed behavior"),
        "  Next step: "
    );
    // A colon deep in the sentence is prose, not a leading label.
    let late = format!(
        "verify the assertion observes the boundary: {}",
        "word ".repeat(12)
    );
    assert_eq!(next_step_prefix(&late), "  Next step: ");
}

#[test]
fn a_refusal_without_a_cause_is_dropped_and_one_with_a_cause_stays() {
    for (step, expected) in [
        (
            "Add a check; no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available.",
            "Add a check",
        ),
        (
            "Add a payload and no actionable repair packet is emitted.",
            "Add a payload",
        ),
    ] {
        assert_eq!(super::without_packet_refusal(step), expected);
    }
    for step in [
        "Add a check; no actionable repair packet is emitted until the target shape is explicit.",
        "Add a check.",
        "",
    ] {
        assert_eq!(super::without_packet_refusal(step), step);
    }
}
