mod app {
    #[allow(non_upper_case_globals)]
    pub static price: u32 = 5;
}

#[test]
fn price_for_zero() {
    use ::app::price;
    let _ = app::price;
    assert_eq!(price(0), 0);
}
