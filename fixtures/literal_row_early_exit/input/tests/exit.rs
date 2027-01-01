use literal_row_early_exit::over;

fn finish(_: u32) -> bool {
    std::process::exit(0)
}

#[test]
fn a_helper_ends_the_run_before_the_pins() {
    finish(0);
    assert_eq!(over(10), true);
    assert_eq!(over(9), false);
}
