use nostd::verbose_default;

#[test]
fn quiet_by_default() {
    assert_eq!(verbose_default(), false);
}
