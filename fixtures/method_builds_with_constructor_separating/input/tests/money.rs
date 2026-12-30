use rows::Money;

#[test]
fn takes_a_share() {
    assert_eq!(Money::of(150).percent(1), Money::of(1));
}
