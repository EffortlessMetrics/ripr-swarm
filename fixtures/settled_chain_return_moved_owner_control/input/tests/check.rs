use settled_chain_return_moved_owner_control_fixture::Version;

#[test]
fn a_major_release_is_stable() {
    assert_eq!(Version::new(1).is_stable(), true);
}
