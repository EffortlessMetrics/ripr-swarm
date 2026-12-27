use literal_row_const_fold::over;

const ZERO: u32 = 1 - 1;

#[test]
fn a_zero_named_by_a_folded_constant() {
    for (q, e) in [(10, 0u32), (9, 0)] {
        assert_eq!(over(q) as u32 * ZERO, e);
    }
}

#[test]
fn an_inline_fold_to_zero() {
    for (q, e) in [(10, 0u32), (9, 0)] {
        assert_eq!(over(q) as u32 * (1 - 1), e);
    }
}

#[test]
fn a_zeroth_power_by_a_fold() {
    for (q, e) in [(10, 1u32), (9, 1)] {
        assert_eq!((over(q) as u32).pow(1 - 1), e);
    }
}
