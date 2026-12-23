use rust_field_collection_method_arg_helper::*;

#[test]
fn extends_the_twin_with_a_helper_field() {
    let mut c = Bag::new();
    c.add(20);
    let mut d = Bag { items: vec![] };
    d.items.extend(make_bag(20).items);
    assert_eq!(c.items, d.items);
}

#[test]
fn extends_the_twin_with_a_helper_vector() {
    let mut c = Bag::new();
    c.add(20);
    let mut d = Bag::new();
    d.items.extend(items_of(20));
    assert_eq!(c.items, d.items.clone());
}

#[test]
fn pushes_an_element_of_a_helper_vector() {
    let mut c = Bag::new();
    c.add(20);
    let mut d = Bag { items: vec![] };
    d.items.push(items_of(20)[0]);
    assert_eq!(c.items, d.items);
}
