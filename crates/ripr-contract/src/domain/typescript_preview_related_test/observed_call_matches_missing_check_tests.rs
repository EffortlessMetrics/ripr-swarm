use super::observed_call_matches_missing_check;

#[test]
fn far_from_boundary_input_does_not_match_equality_missing_check() {
    assert!(!observed_call_matches_missing_check(
        "applyDiscount(10000, 100)",
        "amount == threshold"
    ));
    assert!(!observed_call_matches_missing_check(
        "discountedTotal(20000)",
        "amount == DISCOUNT_THRESHOLD"
    ));
}

#[test]
fn equal_literal_args_match_equality_missing_check() {
    assert!(observed_call_matches_missing_check(
        "applyDiscount(100, 100)",
        "amount == threshold"
    ));
}

#[test]
fn named_constant_in_call_matches_missing_check() {
    assert!(observed_call_matches_missing_check(
        "discountedTotal(DISCOUNT_THRESHOLD)",
        "amount == DISCOUNT_THRESHOLD"
    ));
}
