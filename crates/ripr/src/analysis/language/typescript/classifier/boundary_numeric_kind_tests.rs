#![cfg(test)]

use super::{
    argument_stands_alone_as_literal, numeric_literal_is_bigint, numeric_literals_match_kind,
};

#[test]
fn bigint_suffix_is_detected_for_plain_unsigned_spellings() {
    for (token, want) in [
        ("4n", true),
        ("1_000n", true),
        ("4", false),
        ("-4n", false),
        ("+4n", false),
        ("(4n)", false),
        ("-4", false),
        ("1_000", false),
    ] {
        assert_eq!(numeric_literal_is_bigint(token), want, "{token}");
    }
}

#[test]
fn strict_numeric_kind_requires_matching_bigint_and_number() {
    assert!(numeric_literals_match_kind("4", "4", true));
    assert!(numeric_literals_match_kind("4n", "4n", true));
    assert!(!numeric_literals_match_kind("4n", "4", true));
    assert!(!numeric_literals_match_kind("4", "4n", true));
    assert!(!numeric_literals_match_kind("-4", "4", true));
    assert!(!numeric_literals_match_kind("-4n", "4n", true));
    assert!(numeric_literals_match_kind("1_000n", "1000n", true));
    assert!(!numeric_literals_match_kind("(4n)", "4n", true));
}

#[test]
fn loose_numeric_kind_matches_mixed_value() {
    assert!(numeric_literals_match_kind("4n", "4", false));
    assert!(numeric_literals_match_kind("4", "4n", false));
    assert!(numeric_literals_match_kind("1_000", "1000n", false));
}

#[test]
fn argument_stands_alone_respects_strict_numeric_kind() {
    assert!(argument_stands_alone_as_literal("4", "4", true));
    assert!(!argument_stands_alone_as_literal("4n", "4", true));
    assert!(argument_stands_alone_as_literal("4n", "4", false));
    assert!(argument_stands_alone_as_literal("4n", "4n", true));
    assert!(!argument_stands_alone_as_literal("(4n)", "4n", true));
}
