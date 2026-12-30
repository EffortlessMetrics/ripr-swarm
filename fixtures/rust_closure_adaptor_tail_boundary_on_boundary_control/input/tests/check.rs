use rust_closure_adaptor_tail_boundary_on_boundary_control_fixture::n_big;

#[test]
fn counts_the_boundary_element() {
    assert_eq!(n_big(&[18, 7]), 1);
}
