use rust_field_collection_wrapped_unrun_receiver::*;

#[test]
fn compares_formatted_fields_of_an_unrun_receiver_against_a_literal() {
    let mut c = Bag::new();
    c.add(20);
    let other = Bag { items: vec![20] };
    assert_eq!(format!("{:?}", other.items), format!("{:?}", vec![20]));
}

fn check_formatted_against_literal(b: &Bag) {
    assert_eq!(format!("{:?}", b.items), format!("{:?}", vec![20]));
}

#[test]
fn compares_formatted_fields_of_an_unrun_receiver_inside_a_helper() {
    let mut c = Bag::new();
    c.add(20);
    let other = Bag { items: vec![20] };
    check_formatted_against_literal(&other);
}
