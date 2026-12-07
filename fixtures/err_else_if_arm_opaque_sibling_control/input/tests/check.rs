use err_else_if_arm_opaque_sibling_control_fixture::{OrderError, check};

#[test]
fn too_many_is_refused() {
    assert_eq!(check(12), Err(OrderError::TooMany(2)));
}
