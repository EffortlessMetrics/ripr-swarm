use overflow_pin_wrapped::sum;

#[test]
fn overflowing_sum() {
    assert_eq!(sum(250, 10), 4);
}
