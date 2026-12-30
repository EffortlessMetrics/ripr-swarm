use return_value_discarded_shared_field_name_fixture::Version;

#[test]
fn discarded_value_then_field_read() {
    let v = Version::new(1, 2, "");
    let _ = v.is_stable();
    assert_eq!(v.major, 1);
}

#[test]
fn discarded_value_then_same_named_local() {
    let v = Version::new(1, 2, "");
    let _ = v.is_stable();
    let major = 1;
    assert_eq!(major, 1);
}
