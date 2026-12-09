use rust_operand_literal_early_return_fixture::similarity;

#[test]
fn empty_inputs_are_identical() {
    assert_eq!(100, similarity("", ""));
}
