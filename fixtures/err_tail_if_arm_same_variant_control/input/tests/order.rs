use err_tail_if_arm_same_variant_control_fixture::{OrderError, check};

#[test]
fn too_many_is_refused() {
    assert_eq!(check(4), Err(OrderError::TooMany(2)));
}
