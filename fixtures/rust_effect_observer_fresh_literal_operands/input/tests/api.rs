use rust_effect_observer_fresh_literal_operands::*;

#[test]
fn compares_formatted_fields_of_a_fresh_literal() {
    let mut c = Bag::new();
    c.add(20);
    let other = Bag { items: vec![20] };
    assert_eq!(format!("{:?}", other.items), format!("{:?}", vec![20]));
}

#[test]
fn compares_a_fresh_literal_with_a_struct_literal() {
    let mut c = Bag::new();
    c.add(20);
    let other = Bag { items: vec![20] };
    assert_eq!(other, Bag { items: vec![20] });
}
