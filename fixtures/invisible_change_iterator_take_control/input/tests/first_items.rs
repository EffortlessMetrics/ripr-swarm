use invisible_change_iterator_take_control::first_items;

#[test]
fn three_items_are_kept() {
    assert_eq!(first_items(&[1, 2, 3]), vec![1, 2, 3]);
}
