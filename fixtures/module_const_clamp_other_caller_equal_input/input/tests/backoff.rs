#[test]
fn the_first_delay_is_the_base() {
    assert_eq!(module_const_clamp_other_caller_equal_input::delay_ms(0), 100);
}
