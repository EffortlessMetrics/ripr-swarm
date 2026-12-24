use invisible_change_iterator_take::first_items;

#[test]
fn one_item_is_kept() {
    assert_eq!(first_items(&[1]), vec![1]);
}
