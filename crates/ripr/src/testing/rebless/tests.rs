#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "testing"))]
use super::*;

#[test]
fn rebless_requires_the_explicit_opt_in_value() {
    assert!(!rebless_enabled_for(None));
    assert!(!rebless_enabled_for(Some("")));
    assert!(!rebless_enabled_for(Some("yes")));
    assert!(rebless_enabled_for(Some("1")));
}
