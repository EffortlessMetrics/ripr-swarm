use err_tuple_payload_rebound_local_control_fixture::{check, CartError};

#[test]
fn a_full_count_is_refused() {
    assert_eq!(check(3), Err(CartError::Full(3)));
}
