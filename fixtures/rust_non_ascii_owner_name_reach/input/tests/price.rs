use rust_non_ascii_owner_name_reach_fixture::price;

#[test]
fn big_price() {
    assert_eq!(price(20), 60);
}
