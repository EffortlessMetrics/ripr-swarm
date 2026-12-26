use glob_beside_written_helpers::*;

#[macro_use]
mod more_helpers;

include!("helpers.in");

more_helpers!();

#[test]
fn the_product_is_asserted() {
    assert_eq!(scale(2), 10);
}
