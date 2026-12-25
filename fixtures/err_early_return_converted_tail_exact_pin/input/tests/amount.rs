use err_early_return_converted_tail_exact_pin_fixture::{AmountError, parse_amount};

#[test]
fn a_leading_minus_is_refused_at_zero() {
    assert_eq!(parse_amount("-1"), Err(AmountError::Negative(0)));
}
