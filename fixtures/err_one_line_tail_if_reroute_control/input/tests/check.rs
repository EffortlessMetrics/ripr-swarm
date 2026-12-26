use err_one_line_tail_if_reroute_control_fixture::{OrderError, check};

#[test]
fn too_many_is_refused() {
    assert_eq!(check(60), Err(OrderError::TooMany(2)));
}
