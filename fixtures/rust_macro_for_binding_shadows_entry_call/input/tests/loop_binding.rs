use rust_macro_for_binding_shadows_entry_call_fixture::step;
const _: fn(i32) -> i32 = step;

#[rustfmt::skip]
#[test]
fn calls_only_the_loop_binding() {
    assert!({ for step in [|x: i32| x + 1] { assert_eq!(step(0), 1); } true });
}
