use gated_twin::backend::threshold;

#[test]
fn threshold_at_the_boundary() {
    assert_eq!(threshold(10), 1);
    assert_eq!(threshold(9), 0);
}
