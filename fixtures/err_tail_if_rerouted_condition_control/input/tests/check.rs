use err_tail_if_rerouted_condition_control_fixture::{OrderError, check};

#[test]
fn too_many_is_refused() {
    assert_eq!(check(60), Err(OrderError::TooMany(2)));
}
