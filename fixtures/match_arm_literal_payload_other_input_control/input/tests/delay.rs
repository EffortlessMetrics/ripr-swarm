#[test]
fn second_attempt_waits_nothing() {
    assert_eq!(match_arm_literal_payload_other_input_control::retry_delay(Some(1)), None);
}
