#[test]
fn boundary_price_keeps_full_price() {
    assert_eq!(mk::Meta::new(1).discount(100), 100);
}
