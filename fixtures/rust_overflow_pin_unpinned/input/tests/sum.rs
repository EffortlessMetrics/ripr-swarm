use overflow_pin_unpinned::sum;

#[test]
fn overflowing_sum() {
    assert_eq!(sum(250, 10), 77);
}
