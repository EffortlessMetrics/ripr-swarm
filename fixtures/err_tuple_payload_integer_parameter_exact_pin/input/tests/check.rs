use err_tuple_payload_integer_parameter_exact_pin_fixture::{check, CartError};

#[test]
fn a_full_count_is_refused() {
    assert_eq!(check(3), Err(CartError::Full(5)));
}
