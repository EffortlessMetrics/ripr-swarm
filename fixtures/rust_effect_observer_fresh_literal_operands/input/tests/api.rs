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

fn check_items(b: &Bag) {
    assert_eq!(format!("{:?}", b.items), format!("{:?}", vec![20]));
}

#[test]
fn compares_a_fresh_literal_through_a_same_file_helper() {
    let mut c = Bag::new();
    c.add(20);
    let other = Bag { items: vec![20] };
    check_items(&other);
}
