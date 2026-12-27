use rust_field_collection_helper_literal_argument::*;

fn check(b: &Bag, want: &[u32]) {
    assert_eq!(format!("{:?}", b.items), format!("{:?}", want));
}

#[test]
fn checks_formatted_items_against_a_literal_argument() {
    let mut c = Bag::new();
    c.add(20);
    check(&c, &[20]);
}
