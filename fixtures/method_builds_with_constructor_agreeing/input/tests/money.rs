use rows::Money;

#[test]
fn takes_a_share() {
    assert_eq!(Money::of(1000).percent(20), Money::of(200));
}
