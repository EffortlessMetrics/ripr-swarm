#[test]
fn one_level_up() {
    assert_eq!(unwrap_or_tail_receiver_exact_pin::increment(3), 5);
}
