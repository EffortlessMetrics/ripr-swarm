#[test]
fn one_digit_inputs_take_the_lower_tier() {
    assert_eq!(inline_arm_qualified_other_fixture::digit_tier(5), 1);
}
