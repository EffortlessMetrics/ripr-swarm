use rust_wrapper_fixed_argument_control_fixture::sample_weight;

#[test]
fn sample_weight_is_21() {
    assert_eq!(sample_weight("empty"), 21);
}
