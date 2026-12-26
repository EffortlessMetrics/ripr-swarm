use display_field_unprinted_control_fixture::Version;

#[test]
fn renders_the_version() {
    assert_eq!(format!("{}", Version::new(1, 2, 3)), "1.3");
}
