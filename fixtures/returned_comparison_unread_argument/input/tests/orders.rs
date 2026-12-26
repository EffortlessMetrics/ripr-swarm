use returned_comparison_unread_argument::is_bulk;

#[test]
fn eleven_items_are_bulk() {
    let qty = &11;
    assert_eq!(is_bulk(*qty), true);
}
