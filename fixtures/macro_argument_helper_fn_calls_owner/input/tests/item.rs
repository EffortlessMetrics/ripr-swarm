use macro_argument_helper_fn_calls_owner::*;

#[test]
fn the_block_value_is_asserted() {
    assert_eq!({ fn same(value: bool) -> bool { value } same(over(10)) }, true);
}
