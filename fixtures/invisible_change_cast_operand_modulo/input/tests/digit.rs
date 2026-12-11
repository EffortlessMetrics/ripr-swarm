#[test]
fn ascii_digits_map_to_their_values() {
    assert_eq!(invisible_change_cast_operand_modulo::digit(51), 3);
    assert_eq!(invisible_change_cast_operand_modulo::digit(55), 7);
}
