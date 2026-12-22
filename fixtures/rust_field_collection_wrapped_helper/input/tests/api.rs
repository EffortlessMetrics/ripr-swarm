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

#[test]
fn compares_lengths_with_a_block_wrapped_helper_length() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(c.items.len(), { make_bag(20).items.len() });
}

#[test]
fn compares_lengths_with_an_if_wrapped_helper_length() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(
        c.items.len(),
        (if true {
            make_bag(20).items.len()
        } else {
            0
        })
    );
}

#[test]
fn compares_lengths_with_a_match_wrapped_helper_length() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(
        c.items.len(),
        (match 1 {
            _ => make_bag(20).items.len(),
        })
    );
}

#[test]
fn compares_lengths_against_a_literal_stays_credited() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(c.items.len(), 1);
}

#[test]
fn compares_formatted_helper_items_then_checks_non_empty() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(format!("{:?}", c.items), format!("{:?}", make_bag(20).items));
    assert!(!c.items.is_empty());
}

#[test]
fn compares_block_wrapped_helper_length_then_a_trivial_assertion() {
    let mut c = Bag::new();
    c.add(20);
    assert_eq!(c.items.len(), { make_bag(20).items.len() });
    assert!(true);
}

fn check_formatted_against_helper(b: &Bag) {
    assert_eq!(format!("{:?}", b.items), format!("{:?}", make_bag(20).items));
}

#[test]
fn compares_formatted_helper_items_inside_a_test_helper() {
    let mut c = Bag::new();
    c.add(20);
    check_formatted_against_helper(&c);
}

fn check_formatted_against(b: &Bag, want: &[u32]) {
    assert_eq!(format!("{:?}", b.items), format!("{:?}", want));
}

#[test]
fn compares_formatted_items_against_a_helper_argument_from_a_helper() {
    let mut c = Bag::new();
    c.add(20);
    check_formatted_against(&c, &make_bag(20).items);
}
