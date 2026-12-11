use rust_constant_helper_receipt::{Inventory, Receipt};

fn finish() -> Receipt {
    Receipt { remaining: 0 }
}

#[test]
fn remaining() {
    let mut inv = Inventory::default();
    inv.receive(5);
    let actual = finish();
    assert_eq!(actual, Receipt { remaining: 0 });
}

#[test]
fn remaining_trailing_comma() {
    let mut inv = Inventory::default();
    inv.receive(5);
    let actual = finish();
    assert_eq!(actual, Receipt { remaining: 0 },);
}

#[test]
fn remaining_with_message() {
    let mut inv = Inventory::default();
    inv.receive(5);
    let actual = finish();
    assert_eq!(actual, Receipt { remaining: 0 }, "receipt after receive");
}
