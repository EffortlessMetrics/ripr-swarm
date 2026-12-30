use invisible_change_format_width::padded;

#[test]
fn a_wide_number_is_kept() {
    assert_eq!(padded(12345), "12345");
}
