#[test]
fn early_attempts_double_the_base() {
    assert_eq!(invisible_change_module_const_clamp::delay_ms(0), 100);
    assert_eq!(invisible_change_module_const_clamp::delay_ms(2), 400);
}
