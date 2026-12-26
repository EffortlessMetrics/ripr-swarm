#[test]
fn small_levels_map_to_themselves() {
    assert_eq!(Some(1), invisible_change_call_wrapped_clamp::to_level(1));
    assert_eq!(Some(3), invisible_change_call_wrapped_clamp::to_level(3));
}
