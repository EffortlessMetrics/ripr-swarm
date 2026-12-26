#[test]
fn the_first_delays_double() {
    for (n, want) in [(0, 100), (1, 200)] {
        assert_eq!(module_const_clamp_variable_argument_unpinned::delay_ms(n), want);
    }
}
