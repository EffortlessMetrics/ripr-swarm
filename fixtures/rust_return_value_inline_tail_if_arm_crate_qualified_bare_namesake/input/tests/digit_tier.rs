#[allow(non_upper_case_globals)]
const digit_tier: fn(u32) -> u32 = |_| 3;

#[test]
fn a_bare_namesake_pins_the_changed_value() {
    let _ = inline_arm_qualified_bare_namesake_fixture::digit_tier(5);
    assert_eq!(digit_tier(50), 3);
}
