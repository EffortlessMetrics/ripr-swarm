use err_offset_payload_generic_collection_control_fixture::{Cart, CartError, Lenny, Score};

struct Rows;

impl Lenny for Rows {
    fn len(&self) -> Score {
        Score(3)
    }
}

#[test]
fn a_full_cart_refuses_the_item() {
    let mut cart = Cart { items: vec![1, 2, 3] };
    assert_eq!(cart.add(&Rows), Err(CartError::Full(3)));
}
