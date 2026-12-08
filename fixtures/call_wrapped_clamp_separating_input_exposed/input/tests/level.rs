#[test]
fn the_top_level_is_clamped() {
    assert_eq!(Some(1), call_wrapped_clamp_separating_input_exposed::to_level(1));
    assert_eq!(Some(4), call_wrapped_clamp_separating_input_exposed::to_level(5));
}
