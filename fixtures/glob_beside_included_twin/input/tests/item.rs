use glob_beside_included_twin::*;

include!("twin.in");

#[test]
fn the_product_is_asserted() {
    assert_eq!(scale(2), 10);
}
