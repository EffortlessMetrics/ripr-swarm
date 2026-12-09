#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::oracle_phrase;

#[test]
fn distinct_strength_and_kind_are_joined() {
    assert_eq!(oracle_phrase("strong", "exact value"), "strong exact value");
    assert_eq!(oracle_phrase("none", "unknown"), "none unknown");
}

#[test]
fn kind_that_repeats_the_strength_is_not_doubled() {
    assert_eq!(oracle_phrase("smoke", "smoke only"), "smoke only");
    assert_eq!(oracle_phrase("unknown", "unknown"), "unknown unknown");
}
