use literal_row_folded_residuals::over;

const ZERO: u32 = 0;

#[test]
fn a_qualified_owner_call_folds_away() {
    for (q, e) in [(10, 0), (9, 0)] {
        assert_eq!(literal_row_folded_residuals::over(q) as u32 * 0, e);
    }
}

#[test]
fn a_folded_name_in_a_sum() {
    for (q, e) in [(10, 0u32), (9, 0)] {
        let a = over(q) as u32 * 0;
        assert_eq!(a + 0, e);
    }
}

#[test]
fn a_folded_name_through_a_method() {
    for (q, e) in [(10, 0u32), (9, 0)] {
        let a = over(q) as u32 * 0;
        assert_eq!(a.min(5), e);
    }
}

#[test]
fn a_folded_name_in_a_tuple() {
    for (q, e) in [(10, 0u32), (9, 0)] {
        let a = over(q) as u32 * 0;
        assert_eq!((a, 1), (e, 1));
    }
}

#[test]
fn a_folded_name_two_lets_away() {
    for (q, e) in [(10, 0u32), (9, 0)] {
        let a = over(q) as u32 * 0;
        let b = a;
        let c = b;
        assert_eq!(c, e);
    }
}

#[test]
fn a_negative_float_zero_multiplier() {
    for (q, e) in [(10, 0.0f64), (9, 0.0)] {
        assert_eq!(over(q) as u8 as f64 * -0.0, e);
    }
}

#[test]
fn a_remainder_by_negative_one() {
    for (q, e) in [(10, 0i32), (9, 0)] {
        assert_eq!(over(q) as i32 % -1, e);
    }
}

#[test]
fn a_zero_named_by_a_constant() {
    for (q, e) in [(10, 0u32), (9, 0)] {
        assert_eq!(over(q) as u32 * ZERO, e);
    }
}
