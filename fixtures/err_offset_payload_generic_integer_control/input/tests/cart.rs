use err_offset_payload_generic_integer_control_fixture::{Cart, CartError, Score};

#[test]
fn a_full_cart_refuses_the_item() {
    let mut cart = Cart { items: vec![1, 2, 3] };
    assert_eq!(cart.add(&Score(3)), Err(CartError::Full(3)));
}
