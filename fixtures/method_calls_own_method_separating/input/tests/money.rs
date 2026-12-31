use rows::Money;

#[test]
fn totals() {
    assert_eq!(Money { cents: 2 }.total(2), 8);
}
