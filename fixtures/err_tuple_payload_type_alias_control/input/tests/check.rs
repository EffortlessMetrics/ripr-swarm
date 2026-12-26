use err_tuple_payload_type_alias_control_fixture::{check, CartError, Score};

#[test]
fn a_full_count_is_refused() {
    assert_eq!(check(Score(3)), Err(CartError::Full(3)));
}
