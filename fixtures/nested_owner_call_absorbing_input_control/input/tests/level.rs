#[test]
fn holds_weight() {
    assert_eq!(nested_owner_call_absorbing_input_control::weight(nested_owner_call_absorbing_input_control::weight(0)), 0);
}
