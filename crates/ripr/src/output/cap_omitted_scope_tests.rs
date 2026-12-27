#![cfg(not(ripr_lib_test_skip = "output"))]

use super::cap_may_hide_changed_lines;
use serde_json::json;

#[test]
fn cap_may_hide_changed_lines_when_count_zero() {
    assert!(!cap_may_hide_changed_lines(
        &json!({"cap_omitted_seams": 0})
    ));
    assert!(!cap_may_hide_changed_lines(
        &json!({"cap_omitted_seams": 0, "cap_omitted_seams_may_include_changed_lines": true})
    ));
}

#[test]
fn cap_may_hide_changed_lines_when_explicit_false() {
    assert!(!cap_may_hide_changed_lines(&json!({
        "cap_omitted_seams": 3,
        "cap_omitted_seams_may_include_changed_lines": false
    })));
}

#[test]
fn cap_may_hide_changed_lines_when_explicit_true() {
    assert!(cap_may_hide_changed_lines(&json!({
        "cap_omitted_seams": 1,
        "cap_omitted_seams_may_include_changed_lines": true
    })));
}

#[test]
fn cap_may_hide_changed_lines_when_flag_missing_is_conservative() {
    assert!(cap_may_hide_changed_lines(&json!({"cap_omitted_seams": 2})));
}
