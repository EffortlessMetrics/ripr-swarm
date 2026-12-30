use rust_field_collection_wrapped_pin::*;

#[test]
fn pins_the_formatted_field_to_a_literal() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(format!("{:?}", c.items), "[20]");
}

#[test]
fn pins_the_slice_to_a_literal() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(c.items.as_slice(), &[20]);
}
