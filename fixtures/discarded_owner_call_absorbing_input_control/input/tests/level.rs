#[test]
fn holds_weight() {
    let _u = discarded_owner_call_absorbing_input_control::weight(4);
    assert_eq!(discarded_owner_call_absorbing_input_control::weight(0), 0);
}
