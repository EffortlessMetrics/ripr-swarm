#[test]
fn one_level_up() {
    assert_eq!(unwrap_or_tail_fallback_change_control::increment(3), 4);
}
