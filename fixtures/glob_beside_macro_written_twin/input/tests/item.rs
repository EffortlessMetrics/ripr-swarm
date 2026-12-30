use glob_beside_macro_written_twin::*;

#[macro_use]
mod stand_in;

stand_in!();

#[test]
fn the_product_is_asserted() {
    assert_eq!(scale(2), 10);
}
