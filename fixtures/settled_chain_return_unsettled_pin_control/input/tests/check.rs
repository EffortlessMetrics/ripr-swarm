use settled_chain_return_unsettled_pin_control_fixture::Version;

#[test]
fn a_zero_major_is_not_stable() {
    let v = Version::new(0);
    assert_eq!(v.is_stable(), false);
}
