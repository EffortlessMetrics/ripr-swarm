use invisible_change_let_bound_argument::scale;

#[test]
fn zero_stays_zero() {
    let n = 0;
    assert_eq!(scale(n), 0);
}
