use rust_wrapper_fixed_argument_fixture::sample_weight;

#[test]
fn sample_weight_is_0() {
    assert_eq!(sample_weight("empty"), 0);
}
