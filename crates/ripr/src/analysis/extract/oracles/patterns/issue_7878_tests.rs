#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::is_snapshot_assertion;

#[test]
fn single_bracket_expect_test_comparison_is_a_snapshot_assertion() {
    for line in [
        r#"expect!["w12"].assert_eq(&render(4));"#,
        r#"expect! [["w12"]].assert_eq (&render(4));"#,
        r#"expect_file!["w.txt"].assert_eq(&render(4));"#,
    ] {
        assert!(is_snapshot_assertion(line), "{line}");
    }
}
