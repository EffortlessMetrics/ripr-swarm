#[test]
fn the_delay_saturates() {
    assert_eq!(module_const_clamp_rebound_integer_type::delay_ms(60), 255);
}
