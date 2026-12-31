use rows::Money;

#[test]
fn totals() {
    assert_eq!(Money { cents: 1 }.total(2), 4);
}
