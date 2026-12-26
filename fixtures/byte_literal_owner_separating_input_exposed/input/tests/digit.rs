#[test]
fn ascii_digits_map_to_their_values() {
    assert_eq!(byte_literal_owner_separating_input_exposed::digit(b'3'), 3);
    assert_eq!(byte_literal_owner_separating_input_exposed::digit(b'9'), 0);
}
