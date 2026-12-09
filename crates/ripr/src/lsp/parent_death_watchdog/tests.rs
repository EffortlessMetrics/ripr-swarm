#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::parent_death_detected;

#[test]
fn unchanged_parent_continues() {
    assert!(!parent_death_detected(42, Some(42)));
}

#[test]
fn reparented_parent_stops() {
    assert!(parent_death_detected(42, Some(1)));
}

#[test]
fn missing_lookup_is_not_a_stop() {
    assert!(!parent_death_detected(42, None));
}
