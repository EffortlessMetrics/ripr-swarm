use boolean_refresh::Inventory;

#[test]
fn receiving_five_sets_low_stock() {
    let mut inv = Inventory::default();
    inv.receive(5);
    assert!(inv.is_low());
}
