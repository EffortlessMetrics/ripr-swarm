#[test]
fn ascii_digits_map_to_their_values() {
    assert_eq!(cast_operand_modulo_separating_input_exposed::digit(51), 3);
    assert_eq!(cast_operand_modulo_separating_input_exposed::digit(57), 0);
}
