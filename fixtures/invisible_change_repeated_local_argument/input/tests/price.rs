use invisible_change_repeated_local_argument::price;

#[test]
fn same_input_twice() {
    let a = 2;
    assert_eq!(price(a, a), 5);
}
