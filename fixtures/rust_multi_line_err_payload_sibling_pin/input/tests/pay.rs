use pay::{PayError, pay};

#[test]
fn zero_is_other() {
    assert!(matches!(pay(0), Err(PayError::Other)));
}
