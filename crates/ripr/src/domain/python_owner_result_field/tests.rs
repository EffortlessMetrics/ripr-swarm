#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "domain"))]
use super::*;

const DISCRIMINATOR: &str = "self.timeout_value == <expected value>";

#[test]
fn the_fact_binds_to_its_test_and_field() {
    let line = python_owner_result_field_unread_line("r", "timeout_value", "test_builder");
    assert_eq!(
        python_unread_owner_result_field([line.as_str()], "test_builder", DISCRIMINATOR),
        Some(("r", "timeout_value"))
    );
}

#[test]
fn another_test_field_or_a_second_line_reads_nothing() {
    let line = python_owner_result_field_unread_line("r", "timeout_value", "test_builder");
    let other_field = python_owner_result_field_unread_line("r", "url", "test_builder");
    assert_eq!(
        python_unread_owner_result_field([line.as_str()], "test_other", DISCRIMINATOR),
        None
    );
    assert_eq!(
        python_unread_owner_result_field([other_field.as_str()], "test_builder", DISCRIMINATOR),
        None
    );
    assert_eq!(
        python_unread_owner_result_field(
            [line.as_str(), line.as_str()],
            "test_builder",
            DISCRIMINATOR
        ),
        None
    );
    assert_eq!(
        python_unread_owner_result_field(
            [line.as_str()],
            "test_builder",
            "result.timeout_value == <expected value>"
        ),
        None
    );
    for malformed in [
        "python_owner_result_field_unread: r.timeout_value test_builder",
        "python_owner_result_field_unread: r.x.timeout_value (test_builder)",
        "python_owner_result_field_unread: f(r).timeout_value (test_builder)",
        "python_owner_result_field_unread: timeout_value (test_builder)",
    ] {
        assert_eq!(
            python_unread_owner_result_field([malformed], "test_builder", DISCRIMINATOR),
            None,
            "{malformed}"
        );
    }
    assert_eq!(
        python_unread_owner_result_field(std::iter::empty(), "test_builder", DISCRIMINATOR),
        None
    );
}
