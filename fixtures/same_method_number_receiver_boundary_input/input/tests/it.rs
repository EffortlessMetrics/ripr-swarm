use mk::Buffer;

#[test]
fn far_owner_call_beside_a_number_method_at_the_boundary() {
    let real = Buffer::new();
    assert_eq!(real.wrapping_add(9), 10);
    assert_eq!(5u32.wrapping_add(5), 10);
}
