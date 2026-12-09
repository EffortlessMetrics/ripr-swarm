#[test]
fn boundary_price_keeps_full_price() {
    assert_eq!(mk::Flag::new(1).discount(100), 100);
}
