use invisible_change_owner_named_in_prose::scale;

#[test]
fn zero_stays_zero() {
    // scale must keep zero
    assert_eq!(scale(0), 0, "scale of zero");
}
