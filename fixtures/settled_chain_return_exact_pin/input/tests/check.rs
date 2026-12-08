use settled_chain_return_exact_pin_fixture::Version;

#[test]
fn a_release_is_stable() {
    let v = Version::new(1);
    assert_eq!(v.is_stable(), true);
}
