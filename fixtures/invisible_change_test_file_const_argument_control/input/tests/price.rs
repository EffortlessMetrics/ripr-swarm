use invisible_change_test_file_const_argument_control::price;

const A: u32 = 3;

#[test]
fn same_const_twice() {
    assert_eq!(price(A, A), 7);
}
