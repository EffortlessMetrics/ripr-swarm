use err_offset_payload_dependency_type_control_fixture::{Cart, CartError};

#[test]
fn a_full_cart_refuses_the_item() {
    let mut cart = Cart { items: vec![1, 2, 3] };
    assert_eq!(cart.add(4), Err(CartError::Full(3)));
}
