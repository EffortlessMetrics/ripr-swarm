#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;
use serde_json::json;

#[test]
fn value_path_walks_segments_and_fails_closed_on_any_miss() {
    let doc = json!({"a": {"b": {"c": 7}}, "n": null});
    assert_eq!(value_path(Some(&doc), &["a", "b", "c"]), Some(&json!(7)));
    assert_eq!(value_path(Some(&doc), &[]), Some(&doc));
    assert_eq!(value_path(Some(&doc), &["a", "x", "c"]), None);
    assert_eq!(value_path(Some(&doc), &["a", "b", "c", "d"]), None);
    assert_eq!(value_path(None, &["a"]), None);
    // A present-but-null leaf is a value, not a missing segment.
    assert_eq!(value_path(Some(&doc), &["n"]), Some(&Value::Null));
}

#[test]
fn string_field_code_spans_strings_and_rejects_other_types() {
    let doc = json!({"s": "a`b", "n": 3});
    assert_eq!(string_field(Some(&doc), "s"), "``a`b``");
    assert_eq!(string_field(Some(&doc), "n"), "`not_available`");
    assert_eq!(string_field(Some(&doc), "missing"), "`not_available`");
    assert_eq!(string_field(None, "s"), "`not_available`");
}

#[test]
fn summary_scalars_render_values_and_not_available_for_wrong_types() {
    let doc = json!({"summary": {"n": 5, "neg": -1, "s": "5", "b": false, "z": null}});
    assert_eq!(summary_u64(Some(&doc), "n"), "5");
    // Negative, string and null values are not u64: never coerced.
    assert_eq!(summary_u64(Some(&doc), "neg"), "not_available");
    assert_eq!(summary_u64(Some(&doc), "s"), "not_available");
    assert_eq!(summary_u64(Some(&doc), "z"), "not_available");
    assert_eq!(summary_bool(Some(&doc), "b"), "false");
    assert_eq!(summary_bool(Some(&doc), "n"), "not_available");
    assert_eq!(summary_bool(Some(&doc), "missing"), "not_available");
    // No `summary` object at all, and no document at all.
    assert_eq!(summary_u64(Some(&json!({"n": 5})), "n"), "not_available");
    assert_eq!(summary_bool(None, "b"), "not_available");
}

#[test]
fn summary_string_or_null_separates_missing_null_string_and_invalid() {
    let doc = json!({"summary": {"s": "base", "z": null, "bad": 4}});
    assert_eq!(summary_string_or_null(Some(&doc), "s"), "`base`");
    assert_eq!(summary_string_or_null(Some(&doc), "z"), "`none`");
    assert_eq!(summary_string_or_null(Some(&doc), "bad"), "`invalid`");
    assert_eq!(
        summary_string_or_null(Some(&doc), "missing"),
        "`not_available`"
    );
    assert_eq!(summary_string_or_null(None, "s"), "`not_available`");
}

#[test]
fn first_line_trims_and_keeps_only_the_first_line() {
    assert_eq!(first_line("  head  \nsecond"), "head");
    assert_eq!(first_line("only"), "only");
    assert_eq!(first_line(""), "");
    // A leading blank line is the first line; it does not skip ahead.
    assert_eq!(first_line("\nsecond"), "");
    assert_eq!(first_line("a\r\nb"), "a");
}
