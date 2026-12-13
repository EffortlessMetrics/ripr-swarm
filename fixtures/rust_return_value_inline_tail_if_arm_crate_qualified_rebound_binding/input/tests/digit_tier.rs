#[test]
fn a_rewritten_binding_pins_the_changed_value() {
    let mut got = inline_arm_qualified_rebound_binding_fixture::digit_tier(50);
    (got,) = (3,);
    assert_eq!(got, 3);
}

#[test]
fn a_cloned_over_binding_pins_the_changed_value() {
    let mut got = inline_arm_qualified_rebound_binding_fixture::digit_tier(50);
    got.clone_from(&3);
    assert_eq!(got, 3);
}

#[test]
fn a_loop_shadowed_binding_pins_the_changed_value() {
    let got = inline_arm_qualified_rebound_binding_fixture::digit_tier(50);
    let _ = got;
    for got in [3u32] {
        assert_eq!(got, 3);
    }
}
