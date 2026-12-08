#[test]
fn first_attempt_waits_five() {
    assert_eq!(match_arm_literal_payload_selected::retry_delay(Some(0)), Some(5));
}
