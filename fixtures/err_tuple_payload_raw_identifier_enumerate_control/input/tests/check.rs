use err_tuple_payload_raw_identifier_enumerate_control_fixture::{check, CartError, Coll};

#[test]
fn a_full_collection_is_refused() {
    assert_eq!(check(&Coll(vec![3])), Err(CartError::Full(3)));
}
