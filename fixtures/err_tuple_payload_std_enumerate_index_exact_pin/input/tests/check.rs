use err_tuple_payload_std_enumerate_index_exact_pin_fixture::{check, CartError};

#[test]
fn a_full_slot_is_refused() {
    assert_eq!(check(&[3]), Err(CartError::Full(2)));
}
