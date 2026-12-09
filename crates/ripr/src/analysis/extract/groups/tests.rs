#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::{delimiters_balance, group_end};

#[test]
fn group_end_closes_the_group_it_opens_across_all_kinds() {
    assert_eq!(group_end("(a)", 0), Some(2));
    assert_eq!(group_end("f(a[0], { b })", 1), Some(13));
    assert_eq!(group_end("x.call(a).next(b)", 6), Some(8));
    assert_eq!(group_end("[(a)]", 0), Some(4));
    assert_eq!(group_end("{ (a) }", 0), Some(6));
    // Starts at `open`, not at the first group in the text.
    assert_eq!(group_end("(a)(b)", 3), Some(5));
    // Kinds count toward one depth without matching each other.
    assert_eq!(group_end("(a]", 0), Some(2));
}

#[test]
fn group_end_refuses_an_unclosed_group_or_a_leading_closer() {
    assert_eq!(group_end("(a", 0), None);
    assert_eq!(group_end("f(a, { b )", 1), None);
    assert_eq!(group_end(") (a)", 0), None);
    assert_eq!(group_end("", 0), None);
    assert_eq!(group_end("(a)", 9), None);
}

#[test]
fn delimiters_balance_needs_every_opener_closed_in_order() {
    assert!(delimiters_balance(""));
    assert!(delimiters_balance("f(a[0], { b })"));
    assert!(!delimiters_balance("f(a"));
    assert!(!delimiters_balance("a) (b"));
    assert!(!delimiters_balance("x }"));
    assert!(!delimiters_balance("a["));
    assert!(!delimiters_balance("(a]]"));
}
