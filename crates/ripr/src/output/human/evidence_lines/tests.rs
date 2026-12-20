#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{plain_internal_wording, plain_static_limit, strip_state_token_prefix};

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

#[test]
fn a_static_limit_wire_token_reads_as_plain_words() {
    let producer = "Static limit `missing_import_graph`: the changed line uses dynamic import \
                    syntax; Static limit `dynamic_dispatch` prevents a safe claim";
    let plain = plain_internal_wording(producer);
    assert_eq!(
        plain,
        "Analysis limit (imports not followed): the changed line uses dynamic import syntax; \
         Analysis limit (call target chosen at run time) prevents a safe claim"
    );
    // Every Python preview limit token has its own words, none a bare token.
    for kind in crate::domain::StaticLimitKind::ALL {
        let words = plain_static_limit(kind.as_str());
        assert!(!words.contains('_'), "{words}");
        assert!(!words.is_empty());
    }
    assert_eq!(
        plain_static_limit("rust_call_fact_budget"),
        "rust call fact budget"
    );
}

#[test]
fn missing_discriminator_reads_as_missing_check_in_default_lines() {
    let producer = "boundary constant `LIMIT` in the missing discriminator `x == LIMIT`";
    assert_eq!(
        plain_internal_wording(producer),
        "boundary constant `LIMIT` in the missing check `x == LIMIT`"
    );
}

#[test]
fn text_that_only_looks_like_a_static_limit_label_is_unchanged() {
    for text in [
        "Static limit `Not A Token`: prose",
        "Static limit ``: prose",
        "Static limit `unterminated",
        "static limit `missing_import_graph`: lowercase is not the producer label",
    ] {
        assert_eq!(plain_internal_wording(text), text);
    }
}
