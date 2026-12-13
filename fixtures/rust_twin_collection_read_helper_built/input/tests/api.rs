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

#[test]
fn twin_reassigned_from_a_helper() {
    let mut c = Bag::new();
    c.add(20);
    let mut d = Bag::new();
    d = make_bag(20);
    assert_eq!(c.items, d.items);
}

#[test]
fn twin_bound_by_a_pattern_let() {
    let mut c = Bag::new();
    c.add(20);
    let (d, _n) = (make_bag(20), 1);
    assert_eq!(c.items, d.items);
}

#[test]
fn twin_filled_through_a_borrowing_helper() {
    let mut c = Bag::new();
    c.add(20);
    let mut d = Bag::new();
    fill(&mut d, 20);
    assert_eq!(c.items, d.items);
}
