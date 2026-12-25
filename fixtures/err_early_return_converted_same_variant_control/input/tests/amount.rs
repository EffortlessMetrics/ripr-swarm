use err_early_return_converted_same_variant_control_fixture::{AmountError, parse_amount};

#[test]
fn a_leading_minus_is_refused_at_zero() {
    assert_eq!(parse_amount("-1"), Err(AmountError::Negative(0)));
}
