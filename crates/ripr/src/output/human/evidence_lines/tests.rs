#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::strip_state_token_prefix;

#[test]
fn a_leading_state_token_label_is_dropped_from_the_default_line() {
    let producer = "propagation_unknown: changed value sinks to the owner return value or \
                        constructed object (`5`); all strong assertions observe an unrelated \
                        expression, not the changed sink; propagation unknown";
    let plain = strip_state_token_prefix(producer);
    assert!(!plain.contains("propagation_unknown"), "{plain}");
    assert!(
        plain.starts_with("changed value sinks to the owner return value"),
        "{plain}"
    );
    assert!(plain.ends_with("propagation unknown"), "{plain}");
}

#[test]
fn a_token_that_is_not_a_leading_label_is_left_alone() {
    // The prose tail keeps the plain words; only the label form is rewritten.
    let prose = "changed value sinks to a non-escaping call effect; propagation unknown";
    assert_eq!(strip_state_token_prefix(prose), prose);
    // A token inside a sentence is not a label.
    let inline = "the class is propagation_unknown here";
    assert_eq!(strip_state_token_prefix(inline), inline);
    // A token without the separator is not a label.
    assert_eq!(
        strip_state_token_prefix("propagation_unknown"),
        "propagation_unknown"
    );
}
