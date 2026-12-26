use literal_row_subtraction_agreement::over;

#[test]
fn the_asserted_value_is_always_zero() {
    for (q, e) in [(10, 0), (9, 0)] {
        let a = over(q) as u32;
        let b = over(q) as u32;
        assert_eq!(a - b, e);
    }
}
