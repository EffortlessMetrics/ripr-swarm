use tolerance_macro_early_return_exposed_fixture::similarity;

macro_rules! assert_delta {
    ($x:expr, $y:expr) => {
        assert_delta!($x, $y, 1e-5);
    };
    ($x:expr, $y:expr, $d:expr) => {
        if ($x - $y).abs() > $d {
            panic!("assertion failed: `(left - right).abs() > delta`");
        }
    };
}

#[test]
fn both_empty_are_identical() {
    assert_delta!(1.0, similarity("", ""), 0.1);
}
