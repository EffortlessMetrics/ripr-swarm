use literal_row_dead_pin::over;

#[test]
fn a_panic_between_the_pins() {
    assert_eq!(over(9), false);
    panic!("stop");
    #[rustfmt::skip]
    {
        assert_eq!(over(10), true);
    }
}

#[test]
fn an_exit_between_the_pins() {
    assert_eq!(over(9), false);
    std::process::exit(0);
    #[rustfmt::skip]
    {
        assert_eq!(over(10), true);
    }
}
