use int_guard_early_return_exposed_fixture::ratio;

#[test]
fn a_zero_denominator_reads_as_one() {
    assert_eq!(ratio(3, 0), 1.0);
}
