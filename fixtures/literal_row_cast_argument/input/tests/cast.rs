use literal_row_cast_argument::over;

#[test]
fn a_cast_argument_far_above_the_boundary() {
    assert_eq!(over(-1i64 as u32), true);
}
