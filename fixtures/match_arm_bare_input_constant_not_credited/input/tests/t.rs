use match_arm_bare_input_constant_not_credited::reason;

#[allow(non_upper_case_globals)]
const Zero: Option<u32> = Some(0);

#[test]
fn zero_reason() {
    assert_eq!(reason(Zero), 1);
}
