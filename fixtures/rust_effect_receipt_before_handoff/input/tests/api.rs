use rust_effect_receipt_before_handoff::{Inventory, Receipt};

fn inspect(inv: &Inventory) {
    let _ = inv.is_low();
}

#[test]
fn remaining_stock() {
    let mut inv = Inventory::default();
    inv.receive(5);
    let receipt = inv.ship(2);
    inspect(&inv);
    assert_eq!(receipt, Receipt { remaining: 3 });
}
