#[test]
fn two_digit_inputs_take_the_upper_tier() {
    assert_eq!(inline_arm_qualified_fixture::digit_tier(50), 2);
    assert_eq!(inline_arm_qualified_fixture::digit_tier(5), 1);
}
