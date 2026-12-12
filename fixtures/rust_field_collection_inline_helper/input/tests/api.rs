use rust_field_collection_inline_helper::*;

#[test]
fn compares_a_field_from_a_helper_call() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(c.items, make_bag(20).items);
}

#[test]
fn compares_a_returned_vector_in_reverse_order() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(items_of(20), c.items);
}

#[test]
fn compares_a_local_initialized_from_a_helper_field() {
    let mut c = Bag::new();
    c.add(20);
    let expected = make_bag(20).items;
    assert_eq!(c.items, expected);
}
