use rust_closure_adaptor_tail_boundary_far_fixture::n_big;

#[test]
fn counts_elements_above_eighteen_without_a_boundary_element() {
    assert_eq!(n_big(&[40, 7]), 1);
}
