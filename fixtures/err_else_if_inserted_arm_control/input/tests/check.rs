use err_else_if_inserted_arm_control_fixture::{OrderError, check};

#[test]
fn too_many_is_refused() {
    assert_eq!(check(60), Err(OrderError::TooMany(2)));
}
