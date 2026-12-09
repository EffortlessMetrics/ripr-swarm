#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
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
