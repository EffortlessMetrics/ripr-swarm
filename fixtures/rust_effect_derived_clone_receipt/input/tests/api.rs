use rust_effect_derived_clone_receipt::{Inventory, Receipt};

fn restocked(mut inv: Inventory) -> Inventory {
    if inv.is_low() {
        inv.receive(1);
    }
    inv
}

#[test]
fn observes_stock_from_the_returned_clone() {
    let mut inv = Inventory::default();
    inv.receive(5);
    inv = restocked(inv.clone());
    let receipt = inv.ship(0);
    assert_eq!(receipt, Receipt { remaining: 6 });
}
