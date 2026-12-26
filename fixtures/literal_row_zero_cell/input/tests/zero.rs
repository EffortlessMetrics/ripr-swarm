use literal_row_zero_cell::dbl;

#[test]
fn zero_is_zero_either_way() {
    for (q, e) in [(0, 0)] {
        assert_eq!(dbl(q), e);
    }
}
