#[test]
fn big_boundary() {
    assert_eq!(qual_forward::is_big(10), true);
    assert_eq!(qual_forward::is_big(9), false);
}
