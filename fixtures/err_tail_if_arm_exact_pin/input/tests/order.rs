use err_tail_if_arm_exact_pin_fixture::{OrderError, check};

#[test]
fn too_many_is_refused() {
    assert_eq!(check(4), Err(OrderError::TooMany(2)));
}
