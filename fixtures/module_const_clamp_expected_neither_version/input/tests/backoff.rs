#[test]
fn the_delay_is_capped() {
    assert_eq!(module_const_clamp_expected_neither_version::delay_ms(6), 999);
}
