use macro_argument_fn_shadows_owner::*;

#[test]
fn the_block_value_is_asserted() {
    assert_eq!({ fn over(_: u32) -> bool { true } over(10) }, true);
}
