use super::collapses_owner_call;

#[test]
fn a_literal_zero_multiplier_or_mask_discards_the_call() {
    assert!(collapses_owner_call("over(q) as u32 * 0", "over"));
    assert!(collapses_owner_call("0u32 * (over(q) as u32)", "over"));
    assert!(collapses_owner_call("(over(q) as u8) & 0", "over"));
    assert!(collapses_owner_call("over(q) as u32 % 1", "over"));
    assert!(collapses_owner_call("over(q) && false", "over"));
    assert!(collapses_owner_call("over(q) || true", "over"));
    assert!(collapses_owner_call("over(q) as u32 * 0 == 0", "over"));
}

#[test]
fn a_step_that_keeps_the_value_does_not_collapse() {
    assert!(!collapses_owner_call("over(q)", "over"));
    assert!(!collapses_owner_call("over(q) as u32 * 1", "over"));
    assert!(!collapses_owner_call("over(q) as u32 + 0", "over"));
    assert!(!collapses_owner_call("over(q) as u32 * 2", "over"));
    assert!(!collapses_owner_call("1 % (over(q) as u32 + 1)", "over"));
    assert!(!collapses_owner_call("over(q) && true", "over"));
    assert!(!collapses_owner_call("!over(q)", "over"));
    assert!(!collapses_owner_call("other(q) as u32 * 0", "over"));
    assert!(!collapses_owner_call("over(q) as u32 * Z", "over"));
}
