use err_uncalled_closure_payload_control_fixture::{PayError, pay};

#[test]
fn large_amounts_are_refused() {
    assert_eq!(pay(2000), Err(PayError::Code(8)));
}
