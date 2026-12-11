use return_value_bound_shared_field_name_control_fixture::Version;

#[test]
fn bound_value_named_like_the_field() {
    let v = Version::new(1, 2);
    let major = v.next_major();
    assert_eq!(major, 2);
}
