use err_else_if_final_arm_exact_pin_fixture::{OrderError, check};

#[test]
fn too_few_is_refused() {
    assert_eq!(check(1), Err(OrderError::TooFew(2)));
}
