#[test]
fn the_delay_is_capped() {
    assert_eq!(module_const_clamp_separating_input_exposed::delay_ms(0), 100);
    assert_eq!(module_const_clamp_separating_input_exposed::delay_ms(6), 5_000);
}
