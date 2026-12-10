use display_field_unprinted_control_fixture::Version;

#[test]
fn renders_the_version() {
    assert_eq!(Version::new(1, 2, 3).to_string(), "1.3");
}
