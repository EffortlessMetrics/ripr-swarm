use rust_twin_collection_read_cleared_rerun::*;

#[test]
fn twin_cleared_then_rerun() {
    let mut c = Bag::new();
    c.add(20);
    let mut d = Bag::new();
    d.add(20);
    d.items.clear();
    d.add(20);
    assert_eq!(c.items, d.items);
}
