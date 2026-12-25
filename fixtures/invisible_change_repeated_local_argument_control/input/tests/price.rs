use invisible_change_repeated_local_argument_control::price;

#[test]
fn same_input_twice() {
    let a = 3;
    assert_eq!(price(a, a), 7);
}
