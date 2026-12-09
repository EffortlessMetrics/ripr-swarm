#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;
use serde_json::json;

#[test]
fn path_value_returns_nested_value_or_none() {
    let value = json!({ "a": { "b": 1 } });

    assert_eq!(path_value(&value, &["a", "b"]), Some(&json!(1)));
    assert!(path_value(&value, &["a", "missing"]).is_none());
    assert!(path_value(&value, &["missing"]).is_none());
}

#[test]
fn string_path_returns_owned_string_only_for_string_values() {
    let value = json!({ "a": { "b": "c" }, "count": 1 });

    assert_eq!(string_path(&value, &["a", "b"]), Some("c".to_string()));
    assert!(string_path(&value, &["count"]).is_none());
}
