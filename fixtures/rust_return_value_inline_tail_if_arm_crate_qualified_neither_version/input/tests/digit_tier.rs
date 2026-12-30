#[test]
fn two_digit_inputs_pin_an_unreturned_tier() {
    assert_eq!(inline_arm_qualified_neither_fixture::digit_tier(50), 7);
}
