use literal_row_short_circuit_operand::over2;

#[test]
fn the_other_operand_is_false() {
    assert_eq!(over2(10, 10), false);
}
