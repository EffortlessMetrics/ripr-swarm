use err_tuple_payload_mut_slice_iter_control_fixture::{check, CartError};

#[test]
fn a_full_slot_is_refused() {
    assert_eq!(check(&mut [3]), Err(CartError::Full(3)));
}
