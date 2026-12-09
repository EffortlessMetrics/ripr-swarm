use owner_result_rebound_index_write_fixture::tax;

#[test]
fn index_write_replaces_the_owner_value() {
    let mut amount = [tax(100)];
    amount[0] = 90;
    assert_eq!(amount[0], 90);
}
