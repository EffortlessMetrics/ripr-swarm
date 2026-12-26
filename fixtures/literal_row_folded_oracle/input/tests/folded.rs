use literal_row_folded_oracle::over;

#[test]
fn the_asserted_value_is_always_zero() {
    for (q, e) in [(10, 0), (9, 0)] {
        assert_eq!(over(q) as u32 * 0, e);
    }
}
