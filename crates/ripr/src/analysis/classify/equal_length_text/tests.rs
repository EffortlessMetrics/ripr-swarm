#![cfg(not(ripr_lib_test_skip = "analysis::classify::equal_length_text"))]
use super::{measured_value, texts_are_equally_long};

#[test]
fn only_a_change_of_plain_text_to_as_much_plain_text_keeps_the_length() {
    for (before, after, expected) in [
        ("format!(\"item {n}\")", "format!(\"item-{n}\")", true),
        ("\"on\"", "\"up\"", true),
        ("\"on\".to_string()", "\"up\".to_string()", true),
        ("String::from(\"on\")", "String::from(\"up\")", true),
        ("format!(\"item{n}\")", "format!(\"item-{n}\")", false),
        ("format!(\"a{n}\")", "format!(\"a{m}\")", false),
        ("format!(\"{}\", n)", "format!(\"{}\", m)", false),
        ("format!(\"{n:4}\")", "format!(\"{n:8}\")", false),
        // An escape is one character written as two.
        ("\"a\\n\"", "\"abc\"", false),
        // The text is only an input of the result.
        ("pad(\"on\")", "pad(\"up\")", false),
        ("\"on\"", "\"on\"", false),
    ] {
        assert_eq!(
            texts_are_equally_long(before, after),
            expected,
            "{before} {after}"
        );
    }
}

#[test]
fn a_length_is_read_from_the_value_before_it() {
    for (operand, expected) in [
        ("label(1).len()", Some("label(1)")),
        ("got.is_empty()", Some("got")),
        ("got.chars().count()", Some("got")),
        ("got.lines().count()", None),
        ("got.trim()", None),
        ("got", None),
    ] {
        assert_eq!(measured_value(operand).as_deref(), expected, "{operand}");
    }
}
