#[test]
fn stays_at_the_cap() {
    assert_eq!(unwrap_or_tail_fallback_input_control::increment(10), 10);
}
