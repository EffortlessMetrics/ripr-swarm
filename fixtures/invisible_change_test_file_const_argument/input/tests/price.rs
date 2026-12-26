use invisible_change_test_file_const_argument::price;

const A: u32 = 2;

#[test]
fn same_const_twice() {
    assert_eq!(price(A, A), 5);
}
