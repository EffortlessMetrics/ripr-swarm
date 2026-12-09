use rust_twin_collection_read_helper_built::*;

#[test]
fn twin_built_by_a_helper() {
    let mut c = Bag::new();
    c.add(20);
    let d = make_bag(20);
    assert_eq!(c.items, d.items);
}

#[test]
fn twin_built_by_a_builder() {
    let mut c = Bag::new();
    c.add(20);
    let d = Bag::new().with(20);
    assert_eq!(c.items, d.items);
}
