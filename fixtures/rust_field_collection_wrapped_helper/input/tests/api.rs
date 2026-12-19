use rust_field_collection_wrapped_helper::*;

#[test]
fn compares_a_struct_literal_wrapping_a_helper_field() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(c.items, Bag { items: make_bag(20).items }.items);
}

#[test]
fn compares_formatted_whole_bags() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(format!("{:?}", c), format!("{:?}", make_bag(20)));
}

#[test]
fn compares_formatted_fields_with_a_helper_field() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(
        format!("{:?}", c.items),
        format!("{:?}", make_bag(20).items)
    );
}

#[test]
fn compares_a_formatted_struct_literal_around_a_helper_field() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(
        format!("{:?}", c),
        format!("{:?}", Bag { items: make_bag(20).items })
    );
}

#[test]
fn compares_slices_with_a_helper_slice() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(c.items.as_slice(), make_bag(20).items.as_slice());
}

#[test]
fn compares_a_generic_wrapper_around_a_helper_field() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(c.items, Wrapper { v: make_bag(20).items }.v);
}

#[test]
fn compares_an_ok_turbofish_around_a_helper_result() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(c.items, Ok::<_, ()>(make_bag(20)).unwrap().items);
}

#[test]
fn compares_a_qualified_ok_around_a_helper_result() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(c.items, Result::<_, ()>::Ok(make_bag(20)).unwrap().items);
}

#[test]
fn compares_formatted_fields_with_a_bound_formatted_helper_field() {
    let mut c = Bag::new();
    c.add(20);
    let exp = format!("{:?}", make_bag(20).items);
    assert_eq!(format!("{:?}", c.items), exp);
}
