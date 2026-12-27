use match_arm_result_changed_in_macro_control_fixture::rate;
use std::cell::Cell;

#[test]
fn none_has_its_rate() {
    let got = rate(None);
    dbg!(got.set(2));
    assert_eq!(got, Cell::new(2));
}
