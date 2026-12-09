#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::count_noun;

#[test]
fn one_takes_the_singular() {
    assert_eq!(count_noun(1, "probe", "probes"), "1 probe");
    assert_eq!(count_noun(1, "entry", "entries"), "1 entry");
    assert_eq!(count_noun(1, "finding", "findings"), "1 finding");
}

#[test]
fn zero_and_many_take_the_plural() {
    assert_eq!(count_noun(0, "probe", "probes"), "0 probes");
    assert_eq!(count_noun(2, "attempt", "attempts"), "2 attempts");
}
