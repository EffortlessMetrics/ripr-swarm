#[test]
fn the_second_delay_doubles() {
    let n = 1;
    assert_eq!(module_const_clamp_variable_argument_unpinned::delay_ms(n), 200);
}
