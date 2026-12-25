use err_tuple_payload_double_reference_iter_control_fixture::{check, CartError};

#[test]
fn a_full_slot_is_refused() {
    assert_eq!(check(&&[3][..]), Err(CartError::Full(3)));
}
