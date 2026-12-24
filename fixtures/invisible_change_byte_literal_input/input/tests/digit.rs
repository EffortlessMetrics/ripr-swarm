#[test]
fn ascii_digits_map_to_their_values() {
    assert_eq!(invisible_change_byte_literal_input::digit(b'3'), 3);
    assert_eq!(invisible_change_byte_literal_input::digit(b'7'), 7);
}
