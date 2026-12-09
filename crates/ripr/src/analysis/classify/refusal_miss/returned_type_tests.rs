#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::refusal_miss"))]
use super::{is_property_result_type, returned_type};

fn property(body: &str) -> bool {
    returned_type(body).is_some_and(is_property_result_type)
}

#[test]
fn a_declared_bool_or_test_result_is_a_property_result() {
    for body in [
        "fn holds(x: u32) -> bool {\n    true\n}",
        "fn holds(x: u32) -> TestResult { TestResult::passed() }",
        "fn holds(x: u32) -> quickcheck::TestResult { TestResult::passed() }",
        "fn holds<T: Clone>(x: T) -> bool where T: Copy { true }",
        "fn holds<T>(x: T) -> bool\nwhere\n    T: Copy,\n{ true }",
        "fn holds(f: fn(u32) -> u32) -> bool { true }",
    ] {
        assert!(property(body), "{body}");
    }
}

#[test]
fn an_arrow_outside_the_return_type_is_not_read_as_one() {
    for body in [
        "fn p<F>(f: F) where F: Fn() -> bool { f(); }",
        "fn p<F: Fn() -> bool>(f: F) { f(); }",
        "fn p(f: impl Fn(u32) -> bool) { f(1); }",
        "fn p(x: u32) { let _ = x; }",
        "fn p(x: u32) -> u32 { x }",
        "fn p(x: u32) -> boolean { x }",
    ] {
        assert!(!property(body), "{body}");
    }
}
