use err_tuple_payload_call_control_fixture::{OrderError, check};

#[test]
fn too_many_items_is_rejected_with_its_limit_code() {
    assert_eq!(check(4), Err(OrderError::TooMany(2)));
}
