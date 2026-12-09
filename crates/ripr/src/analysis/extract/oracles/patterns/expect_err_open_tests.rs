#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::{ExpectErrForm, ExpectErrOpen, next_expect_err_open};

#[test]
fn line_start_expect_err_is_not_a_result_read() {
    assert_eq!(next_expect_err_open("expect_err();", 0), None);
    assert_eq!(next_expect_err_open("expect_err(\"too long\");", 0), None);
    assert_eq!(
        next_expect_err_open(".expect_err(\"too long\");", 0),
        Some(ExpectErrOpen {
            start: 0,
            open: 11,
            form: ExpectErrForm::Method,
        })
    );
}

/// #14089: a three-byte identifier char right before `Result` put the
/// two-byte `::` probe inside that char.
#[test]
fn ufcs_result_after_a_wide_identifier_char_does_not_slice_inside_it() {
    // The UFCS anchor starts at `Result`; the wide char is not `::`.
    assert_eq!(
        next_expect_err_open("日本Result::expect_err(\"m\")", 0),
        Some(ExpectErrOpen {
            start: 6,
            open: 24,
            form: ExpectErrForm::ResultUfcs,
        })
    );
    assert_eq!(
        next_expect_err_open("値Result::expect_err(\"m\")", 0),
        Some(ExpectErrOpen {
            start: 3,
            open: 21,
            form: ExpectErrForm::ResultUfcs,
        })
    );
    // ASCII control: a full path still anchors at its first segment.
    assert_eq!(
        next_expect_err_open("x(std::result::Result::expect_err(r, \"m\"))", 0),
        Some(ExpectErrOpen {
            start: 2,
            open: 33,
            form: ExpectErrForm::ResultUfcs,
        })
    );
}
