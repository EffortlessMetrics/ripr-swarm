#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]
use super::{method_owner_name_confirms_probe, names_owner_outside_asserted_method_calls};

#[test]
fn the_asserted_owner_method_call_is_not_a_mention() {
    for text in [
        "assert_eq!(Pair::with(0, 0).capacity(), 0);",
        "assert_eq!(Net::empty().count(), 0);",
        "assert!(value.capacity() >= 1);",
    ] {
        assert!(
            !method_owner_name_confirms_probe(text, text_owner(text)),
            "{text}"
        );
    }
}

#[test]
fn an_independent_call_on_the_other_side_still_confirms_the_owner_name() {
    assert!(super::method_owner_name_confirms_probe(
        "assert_eq!(stack.len(), count_items(&[1, 2, 3, 4]));",
        "len"
    ));
}

#[test]
fn a_bare_name_or_a_path_segment_still_mentions_the_owner() {
    for (text, owner) in [
        ("assert_eq!(count, 3);", "count"),
        ("assert_eq!(count::LIMIT, 3);", "count"),
    ] {
        assert!(
            names_owner_outside_asserted_method_calls(text, owner),
            "{text}"
        );
    }
}

#[test]
fn a_longer_word_containing_the_owner_is_not_a_mention() {
    assert!(!names_owner_outside_asserted_method_calls(
        "assert_eq!(recapacity(), 0);",
        "capacity"
    ));
}

fn text_owner(text: &str) -> &'static str {
    if text.contains("count") {
        "count"
    } else {
        "capacity"
    }
}
