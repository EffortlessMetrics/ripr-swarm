mod app {
    #[allow(non_upper_case_globals)]
    pub static price: u32 = 5;
}

use ::app::price;

#[test]
fn price_for_two() {
    let _ = app::price;
    assert_eq!(price(2), 6);
}
