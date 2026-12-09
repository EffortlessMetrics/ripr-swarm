#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::js_double_quoted;

#[test]
fn js_double_quoted_writes_javascript_escapes() {
    assert_eq!(js_double_quoted("a-b"), "\"a-b\"");
    assert_eq!(js_double_quoted("say \"hi\"\\"), "\"say \\\"hi\\\"\\\\\"");
    assert_eq!(js_double_quoted("é"), "\"é\"");
    assert_eq!(js_double_quoted("a\u{0}b\u{2028}"), "\"a\\u0000b\\u2028\"");
}
