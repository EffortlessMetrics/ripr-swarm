use invisible_change_bound_multiplier_input::{scale_fee, scale_units};

#[test]
fn zero_units() {
    for (input, expected) in [(0, 0), (0, 0)] {
        assert_eq!(scale_units(input), expected);
    }
}

fn zero() -> u32 {
    0
}

#[test]
fn computed_fee() {
    let input = zero();
    assert_eq!(scale_fee(input), 0);
}
